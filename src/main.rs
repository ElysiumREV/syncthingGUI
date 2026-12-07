#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod format;
mod service;
mod syncthing;
mod worker;

use config::{
    default_sync_folder_path, expand_tilde, load_settings, normalize_base_url, AppSettings,
    CloseBehavior,
};
use slint::{CloseRequestResponse, ComponentHandle, Model};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use worker::{spawn_worker, WorkerCommand};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let (initial_settings, initial_notice, should_show_wizard) = load_settings();

    ui.set_settings_url(initial_settings.base_url.clone().into());
    ui.set_settings_api_key(initial_settings.api_key.clone().into());
    ui.set_settings_poll_secs(initial_settings.poll_interval_secs.to_string().into());
    ui.set_settings_ignore_tls(initial_settings.ignore_tls_errors);
    ui.set_settings_close_behavior(initial_settings.close_behavior.to_index());
    ui.set_new_folder_path(default_sync_folder_path().into());
    ui.set_show_setup_wizard(should_show_wizard);

    let allow_close = Arc::new(AtomicBool::new(false));
    let (tx, worker_handle) = spawn_worker(
        ui.as_weak(),
        initial_settings,
        initial_notice,
        Arc::clone(&allow_close),
    );

    // Intercept window close (X button / Hyprland killactive / Alt+F4)
    {
        let ui_weak = ui.as_weak();
        let allow_close = Arc::clone(&allow_close);
        let tx = tx.clone();
        ui.window().on_close_requested(move || {
            if allow_close.load(Ordering::SeqCst) {
                return CloseRequestResponse::HideWindow;
            }
            let Some(ui) = ui_weak.upgrade() else {
                return CloseRequestResponse::HideWindow;
            };

            let syncthing_running = ui.get_connected() || ui.get_service_active();
            if !syncthing_running {
                allow_close.store(true, Ordering::SeqCst);
                return CloseRequestResponse::HideWindow;
            }

            if ui.get_closing_in_progress() {
                return CloseRequestResponse::KeepWindowShown;
            }

            match CloseBehavior::from_index(ui.get_settings_close_behavior()) {
                CloseBehavior::CloseGuiOnly => {
                    allow_close.store(true, Ordering::SeqCst);
                    CloseRequestResponse::HideWindow
                }
                CloseBehavior::StopAndClose => {
                    ui.set_show_close_dialog(true);
                    ui.set_closing_in_progress(true);
                    let _ = tx.send(WorkerCommand::StopSyncthingAndExit);
                    CloseRequestResponse::KeepWindowShown
                }
                CloseBehavior::Ask => {
                    ui.set_remember_close_choice(false);
                    ui.set_show_close_dialog(true);
                    CloseRequestResponse::KeepWindowShown
                }
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_refresh_clicked(move || {
            let _ = tx.send(WorkerCommand::RefreshNow);
        });
    }

    {
        let tx = tx.clone();
        ui.on_rescan_all_clicked(move || {
            let _ = tx.send(WorkerCommand::RescanAll);
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_open_web_ui_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let url = normalize_base_url(&ui.get_settings_url());
                let ui_weak = ui_weak.clone();
                std::thread::spawn(move || {
                    if let Err(err) = open::that_detached(&url) {
                        let msg = format!("Falha ao abrir Web UI ({url}): {err}");
                        let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                            ui.set_banner_error(msg.into());
                        });
                    }
                });
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_open_folder_clicked(move |path| {
            let resolved = expand_tilde(path.as_str());
            let ui_weak = ui_weak.clone();
            std::thread::spawn(move || {
                if let Err(err) = service::open_folder_in_file_manager(&resolved) {
                    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                        ui.set_banner_error(err.into());
                    });
                }
            });
        });
    }

    {
        let tx = tx.clone();
        ui.on_rescan_folder_clicked(move |id| {
            let _ = tx.send(WorkerCommand::RescanFolder(id.to_string()));
        });
    }

    {
        let tx = tx.clone();
        ui.on_toggle_folder_pause_clicked(move |id, paused| {
            let _ = tx.send(WorkerCommand::ToggleFolderPause {
                id: id.to_string(),
                paused,
            });
        });
    }

    {
        let tx = tx.clone();
        ui.on_toggle_device_pause_clicked(move |id, paused| {
            let _ = tx.send(WorkerCommand::ToggleDevicePause {
                id: id.to_string(),
                paused,
            });
        });
    }

    // Edit folder & sharing callbacks
    {
        let tx = tx.clone();
        ui.on_edit_folder_clicked(move |id| {
            let _ = tx.send(WorkerCommand::OpenEditFolder(id.to_string()));
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_edit_folder_toggle_share(move |idx, shared| {
            if let Some(ui) = ui_weak.upgrade() {
                let model = ui.get_edit_folder_share_devices();
                let idx_usize = idx as usize;
                if let Some(mut row) = model.row_data(idx_usize) {
                    row.shared = shared;
                    model.set_row_data(idx_usize, row);
                }
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_save_edit_folder_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let model = ui.get_edit_folder_share_devices();
                let mut shared_device_ids = Vec::new();
                for i in 0..model.row_count() {
                    if let Some(row) = model.row_data(i) {
                        if row.shared {
                            shared_device_ids.push(row.id.to_string());
                        }
                    }
                }
                let _ = tx.send(WorkerCommand::UpdateFolder {
                    id: ui.get_edit_folder_id().to_string(),
                    label: ui.get_edit_folder_label().to_string(),
                    folder_type_idx: ui.get_edit_folder_type(),
                    shared_device_ids,
                });
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_delete_folder_confirmed(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let id = ui.get_edit_folder_id().to_string();
                let _ = tx.send(WorkerCommand::DeleteFolder(id));
            }
        });
    }

    // Edit & remove device callbacks
    {
        let ui_weak = ui.as_weak();
        ui.on_edit_device_clicked(move |id, name| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_edit_device_id(id);
                ui.set_edit_device_name(name);
                ui.set_confirm_delete_device(false);
                ui.set_show_edit_device(true);
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_save_edit_device_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = tx.send(WorkerCommand::RenameDevice {
                    id: ui.get_edit_device_id().to_string(),
                    name: ui.get_edit_device_name().to_string(),
                });
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_delete_device_confirmed(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let id = ui.get_edit_device_id().to_string();
                let _ = tx.send(WorkerCommand::DeleteDevice(id));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_copy_text_clicked(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                match service::copy_to_clipboard(text.as_str()) {
                    Ok(()) => ui.set_notice_text("ID copiado para a área de transferência!".into()),
                    Err(err) => ui.set_banner_error(err.into()),
                }
            }
        });
    }

    // Pending devices & folders callbacks
    {
        let tx = tx.clone();
        ui.on_accept_pending_device_clicked(move |id, name| {
            let _ = tx.send(WorkerCommand::AcceptPendingDevice {
                id: id.to_string(),
                name: name.to_string(),
            });
        });
    }

    {
        let tx = tx.clone();
        ui.on_dismiss_pending_device_clicked(move |id| {
            let _ = tx.send(WorkerCommand::DismissPendingDevice(id.to_string()));
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_accept_pending_folder_clicked(
            move |folder_id, label, offered_by_id, offered_by_name, already_exists| {
                if already_exists {
                    let _ = tx.send(WorkerCommand::AcceptPendingFolder {
                        folder_id: folder_id.to_string(),
                        label: label.to_string(),
                        path: String::new(),
                        folder_type_idx: 0,
                        offered_by_id: offered_by_id.to_string(),
                    });
                } else if let Some(ui) = ui_weak.upgrade() {
                    let base = PathBuf::from(default_sync_folder_path());
                    let suggested = base
                        .parent()
                        .unwrap_or(&base)
                        .join(label.as_str())
                        .to_string_lossy()
                        .to_string();
                    ui.set_accept_folder_id(folder_id);
                    ui.set_accept_folder_label(label);
                    ui.set_accept_folder_path(suggested.into());
                    ui.set_accept_folder_type(0);
                    ui.set_accept_folder_offered_by_id(offered_by_id);
                    ui.set_accept_folder_offered_by_name(offered_by_name);
                    ui.set_show_accept_folder(true);
                }
            },
        );
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_confirm_accept_folder_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = tx.send(WorkerCommand::AcceptPendingFolder {
                    folder_id: ui.get_accept_folder_id().to_string(),
                    label: ui.get_accept_folder_label().to_string(),
                    path: ui.get_accept_folder_path().to_string(),
                    folder_type_idx: ui.get_accept_folder_type(),
                    offered_by_id: ui.get_accept_folder_offered_by_id().to_string(),
                });
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_dismiss_pending_folder_clicked(move |folder_id, device_id| {
            let _ = tx.send(WorkerCommand::DismissPendingFolder {
                folder_id: folder_id.to_string(),
                device_id: device_id.to_string(),
            });
        });
    }

    // Native folder picker (runs on a separate thread to never block Slint UI)
    {
        let ui_weak = ui.as_weak();
        ui.on_pick_folder_clicked(move |target| {
            let current_path = ui_weak
                .upgrade()
                .map(|ui| {
                    if target == 1 {
                        ui.get_accept_folder_path().to_string()
                    } else {
                        ui.get_new_folder_path().to_string()
                    }
                })
                .unwrap_or_default();

            let ui_weak = ui_weak.clone();
            std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new().set_title("Escolher pasta para sincronizar");
                let start_dir = expand_tilde(&current_path);
                if start_dir.is_dir() {
                    dialog = dialog.set_directory(&start_dir);
                } else if let Some(parent) = start_dir.parent() {
                    if parent.is_dir() {
                        dialog = dialog.set_directory(parent);
                    }
                }

                if let Some(picked) = dialog.pick_folder() {
                    let chosen = picked.to_string_lossy().to_string();
                    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                        if target == 1 {
                            ui.set_accept_folder_path(chosen.into());
                        } else {
                            ui.set_new_folder_path(chosen.into());
                        }
                    });
                }
            });
        });
    }

    {
        let tx = tx.clone();
        ui.on_auto_detect_clicked(move || {
            let _ = tx.send(WorkerCommand::AutoDetectConfig);
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_save_settings_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let poll_secs = ui
                    .get_settings_poll_secs()
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(2)
                    .clamp(1, 60);

                let new_settings = AppSettings {
                    base_url: normalize_base_url(&ui.get_settings_url()),
                    api_key: ui.get_settings_api_key().trim().to_string(),
                    poll_interval_secs: poll_secs,
                    ignore_tls_errors: ui.get_settings_ignore_tls(),
                    close_behavior: CloseBehavior::from_index(ui.get_settings_close_behavior()),
                    setup_completed: true,
                };
                let _ = tx.send(WorkerCommand::UpdateSettings(new_settings));
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_service_start_clicked(move || {
            let _ = tx.send(WorkerCommand::StartService);
        });
    }

    {
        let tx = tx.clone();
        ui.on_service_stop_clicked(move || {
            let _ = tx.send(WorkerCommand::StopService);
        });
    }

    {
        let tx = tx.clone();
        ui.on_service_restart_clicked(move || {
            let _ = tx.send(WorkerCommand::RestartService);
        });
    }

    {
        let tx = tx.clone();
        ui.on_service_autostart_toggled(move |enabled| {
            let _ = tx.send(WorkerCommand::SetAutostart(enabled));
        });
    }

    {
        let tx = tx.clone();
        ui.on_close_behavior_selected(move |idx| {
            let _ = tx.send(WorkerCommand::SaveCloseBehavior(CloseBehavior::from_index(
                idx,
            )));
        });
    }

    // Setup wizard callbacks
    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_open_wizard_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_wizard_step(0);
                ui.set_wizard_info("".into());
                ui.set_wizard_error("".into());
                ui.set_show_setup_wizard(true);
            }
            let _ = tx.send(WorkerCommand::CheckEnvironment);
        });
    }

    {
        let tx = tx.clone();
        ui.on_wizard_check_env_clicked(move || {
            let _ = tx.send(WorkerCommand::CheckEnvironment);
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_wizard_auto_setup_clicked(move || {
            let enable_autostart = ui_weak
                .upgrade()
                .map(|ui| ui.get_wizard_enable_autostart())
                .unwrap_or(true);
            let _ = tx.send(WorkerCommand::RunInitialSetup { enable_autostart });
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_wizard_rename_device_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let name = ui.get_wizard_device_name().to_string();
                let _ = tx.send(WorkerCommand::RenameLocalDevice(name));
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_add_folder_submitted(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = tx.send(WorkerCommand::AddFolder {
                    label: ui.get_new_folder_label().to_string(),
                    path: ui.get_new_folder_path().to_string(),
                    folder_type_idx: ui.get_new_folder_type(),
                    share_with_all: ui.get_new_folder_share_all(),
                });
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_add_device_submitted(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = tx.send(WorkerCommand::AddDevice {
                    device_id: ui.get_new_device_id().to_string(),
                    name: ui.get_new_device_name().to_string(),
                    share_existing_folders: ui.get_new_device_share_folders(),
                });
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_copy_local_id_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let full_id = ui.get_full_local_id_text().to_string();
                if full_id.is_empty() {
                    return;
                }
                match service::copy_to_clipboard(&full_id) {
                    Ok(()) => {
                        let msg = "ID deste dispositivo copiado para a área de transferência!";
                        ui.set_notice_text(msg.into());
                        ui.set_wizard_info(msg.into());
                        ui.set_wizard_error("".into());
                    }
                    Err(err) => {
                        ui.set_wizard_error(err.clone().into());
                        ui.set_banner_error(err.into());
                    }
                }
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_wizard_finish_clicked(move || {
            let _ = tx.send(WorkerCommand::CompleteSetup);
        });
    }

    // Close dialog actions
    {
        let ui_weak = ui.as_weak();
        let allow_close = Arc::clone(&allow_close);
        let tx = tx.clone();
        ui.on_close_gui_only_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if ui.get_remember_close_choice() {
                    let _ = tx.send(WorkerCommand::SaveCloseBehavior(
                        CloseBehavior::CloseGuiOnly,
                    ));
                }
                allow_close.store(true, Ordering::SeqCst);
                let _ = ui.hide();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let tx = tx.clone();
        ui.on_close_and_stop_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if ui.get_remember_close_choice() {
                    let _ = tx.send(WorkerCommand::SaveCloseBehavior(
                        CloseBehavior::StopAndClose,
                    ));
                }
                ui.set_closing_in_progress(true);
                let _ = tx.send(WorkerCommand::StopSyncthingAndExit);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_close_cancel_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if !ui.get_closing_in_progress() {
                    ui.set_show_close_dialog(false);
                }
            }
        });
    }

    let result = ui.run();
    let _ = tx.send(WorkerCommand::Shutdown);
    let _ = worker_handle.join();
    result
}
