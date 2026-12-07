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
use slint::{CloseRequestResponse, ComponentHandle};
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
                if let Err(err) = open::that(&url) {
                    ui.set_banner_error(format!("Falha ao abrir Web UI ({url}): {err}").into());
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_open_folder_clicked(move |path| {
            let resolved = expand_tilde(path.as_str());
            if let Err(err) = open::that(&resolved) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_banner_error(
                        format!("Falha ao abrir pasta {}: {err}", resolved.display()).into(),
                    );
                }
            }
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
