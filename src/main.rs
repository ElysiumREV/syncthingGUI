#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod format;
mod instance;
mod notify;
mod qr;
mod service;
mod syncthing;
mod tray;
mod updater;
mod worker;

use config::{
    default_sync_folder_path, expand_tilde, load_settings, normalize_base_url, AppSettings,
    CloseBehavior,
};
use slint::{CloseRequestResponse, ComponentHandle, Model};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use syncthing::SyncthingOptions;
use tray::{TrayAction, TrayController};
use worker::{spawn_worker, WorkerCommand};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("syncthing-gui {}", updater::CURRENT_VERSION);
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "syncthing-gui {}\n\n\
             Uso: syncthing-gui [OPÇÕES]\n\n\
             Opções:\n  \
               -m, --minimized   Inicia minimizado na bandeja do sistema\n  \
               --install         Instala no espaço do usuário (~/.local/bin, sem sudo)\n  \
               --uninstall       Remove a instalação do usuário (~/.local/bin e atalho)\n  \
               --check-update    Verifica se há nova versão disponível no GitHub\n  \
               -V, --version     Exibe a versão atual\n  \
               -h, --help        Exibe esta ajuda",
            updater::CURRENT_VERSION
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--check-update") {
        match updater::check_for_update(false) {
            Ok(updater::UpdateCheckResult::Available(info)) => {
                println!("Nova versão disponível: {} ({})", info.tag, info.release_url);
                return Ok(());
            }
            Ok(updater::UpdateCheckResult::UpToDate { current_version }) => {
                println!("Você já está na versão mais recente (v{current_version}).");
                return Ok(());
            }
            Err(err) => {
                eprintln!("Erro: {err}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--install") {
        match notify::install_linux_desktop_entry() {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(err) => {
                eprintln!("Erro: {err}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--uninstall") {
        match notify::uninstall_linux_user_app() {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(err) => {
                eprintln!("Erro: {err}");
                std::process::exit(1);
            }
        }
    }

    updater::cleanup_old_binary();

    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "-m");
    let is_restarting = args.iter().any(|a| a == "--restarting");

    let window_visible = Arc::new(AtomicBool::new(false));
    let wake_ui_slot: Arc<OnceLock<slint::Weak<AppWindow>>> = Arc::new(OnceLock::new());
    let worker_tx_slot: Arc<OnceLock<std::sync::mpsc::Sender<WorkerCommand>>> =
        Arc::new(OnceLock::new());

    let instance_guard = match instance::acquire_or_wake(
        {
            let wake_ui_slot = Arc::clone(&wake_ui_slot);
            let window_visible = Arc::clone(&window_visible);
            let worker_tx_slot = Arc::clone(&worker_tx_slot);
            Arc::new(move || {
                if let Some(ui_weak) = wake_ui_slot.get() {
                    let wv = Arc::clone(&window_visible);
                    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                        let _ = ui.show();
                        wv.store(true, Ordering::SeqCst);
                    });
                }
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::RefreshNow);
                }
            })
        },
        is_restarting,
    ) {
        instance::InstanceAcquisition::Primary(guard) => guard,
        instance::InstanceAcquisition::AlreadyRunning => return Ok(()),
    };

    let ui = AppWindow::new()?;
    // Must be called after AppWindow::new() creates the Slint context and before ui.show(),
    // so Wayland/X11 receive app_id / WM_CLASS = "syncthing-gui".
    let _ = slint::set_xdg_app_id("syncthing-gui");
    let _ = wake_ui_slot.set(ui.as_weak());
    let (initial_settings, initial_notice, should_show_wizard) = load_settings();
    let (can_self_update, current_exe_path) = updater::current_exe_info();

    ui.set_settings_url(initial_settings.base_url.clone().into());
    ui.set_settings_api_key(initial_settings.api_key.clone().into());
    ui.set_settings_poll_secs(initial_settings.poll_interval_secs.to_string().into());
    ui.set_settings_ignore_tls(initial_settings.ignore_tls_errors);
    ui.set_settings_close_behavior(initial_settings.close_behavior.to_index());
    ui.set_settings_notifications(initial_settings.notifications_enabled);
    ui.set_settings_check_updates(initial_settings.check_updates_enabled);
    ui.set_settings_include_prereleases(initial_settings.include_prereleases);
    ui.set_app_version(format!("v{}", updater::CURRENT_VERSION).into());
    ui.set_app_exe_path(current_exe_path.to_string_lossy().to_string().into());
    ui.set_update_can_self_update(can_self_update);
    ui.set_desktop_entry_supported(notify::desktop_entry_supported());
    ui.set_desktop_entry_installed(notify::desktop_entry_installed());
    ui.set_new_folder_path(default_sync_folder_path().into());
    ui.set_show_setup_wizard(should_show_wizard);

    let tray = {
        let ui_weak = ui.as_weak();
        let window_visible = Arc::clone(&window_visible);
        let worker_tx_slot = Arc::clone(&worker_tx_slot);
        Arc::new(TrayController::spawn(Arc::new(move |action| match action {
            TrayAction::ShowWindow => {
                let wv = Arc::clone(&window_visible);
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    let _ = ui.show();
                    wv.store(true, Ordering::SeqCst);
                });
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::RefreshNow);
                }
            }
            TrayAction::ToggleWindow => {
                let wv = Arc::clone(&window_visible);
                let tx_slot = Arc::clone(&worker_tx_slot);
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    if wv.load(Ordering::SeqCst) {
                        let _ = ui.hide();
                        wv.store(false, Ordering::SeqCst);
                    } else {
                        let _ = ui.show();
                        wv.store(true, Ordering::SeqCst);
                        if let Some(tx) = tx_slot.get() {
                            let _ = tx.send(WorkerCommand::RefreshNow);
                        }
                    }
                });
            }
            TrayAction::RescanAll => {
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::RescanAll);
                }
            }
            TrayAction::PauseAll => {
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::PauseAllDevices);
                }
            }
            TrayAction::ResumeAll => {
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::ResumeAllDevices);
                }
            }
            TrayAction::OpenWebUi => {
                let _ = ui_weak.upgrade_in_event_loop(|ui| {
                    let url = normalize_base_url(&ui.get_settings_url());
                    std::thread::spawn(move || {
                        let _ = open::that_detached(&url);
                    });
                });
            }
            TrayAction::StartService => {
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::StartService);
                }
            }
            TrayAction::QuitGuiOnly => {
                let _ = slint::invoke_from_event_loop(|| {
                    let _ = slint::quit_event_loop();
                });
            }
            TrayAction::QuitAndStopSyncthing => {
                if let Some(tx) = worker_tx_slot.get() {
                    let _ = tx.send(WorkerCommand::StopSyncthingAndExit);
                } else {
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                }
            }
        })))
    };

    let tray_active = tray.is_active();
    ui.set_tray_available(tray_active);

    let restart_exe_on_exit: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));

    let (tx, worker_handle) = spawn_worker(
        ui.as_weak(),
        initial_settings,
        initial_notice,
        Arc::clone(&tray),
        Arc::clone(&window_visible),
        Arc::clone(&restart_exe_on_exit),
    );
    let _ = worker_tx_slot.set(tx.clone());

    // Intercept window close (X button / Hyprland killactive / Alt+F4)
    {
        let ui_weak = ui.as_weak();
        let window_visible = Arc::clone(&window_visible);
        let tx = tx.clone();
        ui.window().on_close_requested(move || {
            let Some(ui) = ui_weak.upgrade() else {
                let _ = slint::quit_event_loop();
                return CloseRequestResponse::HideWindow;
            };

            if ui.get_closing_in_progress() {
                return CloseRequestResponse::KeepWindowShown;
            }

            let behavior = CloseBehavior::from_index(ui.get_settings_close_behavior());
            let syncthing_running = ui.get_connected() || ui.get_service_active();

            match behavior {
                CloseBehavior::MinimizeToTray if tray_active => {
                    window_visible.store(false, Ordering::SeqCst);
                    CloseRequestResponse::HideWindow
                }
                CloseBehavior::CloseGuiOnly => {
                    window_visible.store(false, Ordering::SeqCst);
                    let _ = slint::quit_event_loop();
                    CloseRequestResponse::HideWindow
                }
                CloseBehavior::StopAndClose => {
                    if syncthing_running {
                        ui.set_show_close_dialog(true);
                        ui.set_closing_in_progress(true);
                        let _ = tx.send(WorkerCommand::StopSyncthingAndExit);
                        CloseRequestResponse::KeepWindowShown
                    } else {
                        window_visible.store(false, Ordering::SeqCst);
                        let _ = slint::quit_event_loop();
                        CloseRequestResponse::HideWindow
                    }
                }
                _ => {
                    if !syncthing_running && !tray_active {
                        window_visible.store(false, Ordering::SeqCst);
                        let _ = slint::quit_event_loop();
                        return CloseRequestResponse::HideWindow;
                    }
                    if !syncthing_running {
                        // Syncthing already offline: close cleanly without nagging
                        window_visible.store(false, Ordering::SeqCst);
                        let _ = slint::quit_event_loop();
                        return CloseRequestResponse::HideWindow;
                    }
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
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_toggle_pause_all_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if ui.get_all_devices_paused() {
                    let _ = tx.send(WorkerCommand::ResumeAllDevices);
                } else {
                    let _ = tx.send(WorkerCommand::PauseAllDevices);
                }
            }
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_save_syncthing_options_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let recv = ui
                    .get_settings_max_recv_kbps()
                    .trim()
                    .parse::<i64>()
                    .unwrap_or(0)
                    .max(0);
                let send = ui
                    .get_settings_max_send_kbps()
                    .trim()
                    .parse::<i64>()
                    .unwrap_or(0)
                    .max(0);
                let _ = tx.send(WorkerCommand::UpdateOptions(SyncthingOptions {
                    max_recv_kbps: recv,
                    max_send_kbps: send,
                    limit_bandwidth_in_lan: ui.get_opt_limit_lan(),
                    global_announce_enabled: ui.get_opt_global_discovery(),
                    local_announce_enabled: ui.get_opt_local_discovery(),
                    relays_enabled: ui.get_opt_relays(),
                    nat_enabled: ui.get_opt_nat(),
                }));
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_restart_syncthing_api_clicked(move || {
            let _ = tx.send(WorkerCommand::RestartSyncthingApi);
        });
    }

    {
        let tx = tx.clone();
        ui.on_clear_system_errors_clicked(move || {
            let _ = tx.send(WorkerCommand::ClearSystemErrors);
        });
    }

    {
        let tx = tx.clone();
        ui.on_load_activity_clicked(move || {
            let _ = tx.send(WorkerCommand::LoadActivity);
        });
    }

    {
        let tx = tx.clone();
        ui.on_revert_folder_clicked(move |id| {
            let _ = tx.send(WorkerCommand::RevertFolder(id.to_string()));
        });
    }

    {
        let tx = tx.clone();
        ui.on_override_folder_clicked(move |id| {
            let _ = tx.send(WorkerCommand::OverrideFolder(id.to_string()));
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_show_qr_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let full_id = ui.get_full_local_id_text().to_string();
                if let Some(img) = qr::render_qr_image(&full_id) {
                    ui.set_qr_image(img);
                    ui.set_show_qr_modal(true);
                }
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_folder_details_clicked(move |id| {
            let _ = tx.send(WorkerCommand::OpenFolderDetails(id.to_string()));
        });
    }

    {
        let tx = tx.clone();
        ui.on_delete_conflict_clicked(move |folder_id, full_path| {
            let _ = tx.send(WorkerCommand::DeleteConflictFile {
                folder_id: folder_id.to_string(),
                full_path: full_path.to_string(),
            });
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
                let rescan_interval_s = ui
                    .get_edit_folder_rescan_secs()
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(3600);
                let _ = tx.send(WorkerCommand::UpdateFolder {
                    id: ui.get_edit_folder_id().to_string(),
                    label: ui.get_edit_folder_label().to_string(),
                    folder_type_idx: ui.get_edit_folder_type(),
                    shared_device_ids,
                    fs_watcher_enabled: ui.get_edit_folder_watcher(),
                    rescan_interval_s,
                    versioning_type_idx: ui.get_edit_folder_versioning_type(),
                    versioning_param: ui.get_edit_folder_versioning_param().to_string(),
                    ignores_text: ui.get_edit_folder_ignores().to_string(),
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
        let tx = tx.clone();
        ui.on_edit_device_clicked(move |id, _name| {
            let _ = tx.send(WorkerCommand::OpenEditDevice(id.to_string()));
        });
    }

    {
        let tx = tx.clone();
        let ui_weak = ui.as_weak();
        ui.on_save_edit_device_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = tx.send(WorkerCommand::UpdateDevice {
                    id: ui.get_edit_device_id().to_string(),
                    name: ui.get_edit_device_name().to_string(),
                    addresses_csv: ui.get_edit_device_addresses().to_string(),
                    compression_idx: ui.get_edit_device_compression(),
                    auto_accept_folders: ui.get_edit_device_auto_accept(),
                    introducer: ui.get_edit_device_introducer(),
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
                    Ok(()) => {
                        let msg = "ID copiado para a área de transferência!";
                        ui.set_notice_text(msg.into());
                        let ui_weak = ui_weak.clone();
                        slint::Timer::single_shot(std::time::Duration::from_secs(4), move || {
                            if let Some(ui) = ui_weak.upgrade() {
                                if ui.get_notice_text() == msg {
                                    ui.set_notice_text("".into());
                                }
                            }
                        });
                    }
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

    // Native folder picker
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
                let mut dialog =
                    rfd::FileDialog::new().set_title("Escolher pasta para sincronizar");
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
                    notifications_enabled: ui.get_settings_notifications(),
                    check_updates_enabled: ui.get_settings_check_updates(),
                    include_prereleases: ui.get_settings_include_prereleases(),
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

    {
        let tx = tx.clone();
        ui.on_notifications_toggled(move |enabled| {
            let _ = tx.send(WorkerCommand::SetNotificationsEnabled(enabled));
        });
    }

    {
        let tx = tx.clone();
        ui.on_install_desktop_entry_clicked(move || {
            let _ = tx.send(WorkerCommand::InstallDesktopEntry);
        });
    }

    {
        let tx = tx.clone();
        ui.on_check_updates_clicked(move || {
            let _ = tx.send(WorkerCommand::CheckUpdates { manual: true });
        });
    }

    {
        let tx = tx.clone();
        ui.on_apply_update_clicked(move || {
            let _ = tx.send(WorkerCommand::ApplyUpdate);
        });
    }

    {
        let tx = tx.clone();
        ui.on_open_update_release_clicked(move || {
            let _ = tx.send(WorkerCommand::OpenUpdateReleasePage);
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_dismiss_update_banner_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_update_banner_dismissed(true);
            }
        });
    }

    {
        let tx = tx.clone();
        ui.on_check_updates_toggled(move |enabled| {
            let _ = tx.send(WorkerCommand::SetCheckUpdatesEnabled(enabled));
        });
    }

    {
        let tx = tx.clone();
        ui.on_include_prereleases_toggled(move |enabled| {
            let _ = tx.send(WorkerCommand::SetIncludePrereleases(enabled));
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
                        let ui_weak = ui_weak.clone();
                        slint::Timer::single_shot(std::time::Duration::from_secs(4), move || {
                            if let Some(ui) = ui_weak.upgrade() {
                                if ui.get_notice_text() == msg {
                                    ui.set_notice_text("".into());
                                }
                            }
                        });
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
        let window_visible = Arc::clone(&window_visible);
        let tx = tx.clone();
        ui.on_close_minimize_to_tray_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if ui.get_remember_close_choice() {
                    let _ = tx.send(WorkerCommand::SaveCloseBehavior(
                        CloseBehavior::MinimizeToTray,
                    ));
                }
                ui.set_show_close_dialog(false);
                window_visible.store(false, Ordering::SeqCst);
                let _ = ui.hide();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let window_visible = Arc::clone(&window_visible);
        let tx = tx.clone();
        ui.on_close_gui_only_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if ui.get_remember_close_choice() {
                    let _ = tx.send(WorkerCommand::SaveCloseBehavior(
                        CloseBehavior::CloseGuiOnly,
                    ));
                }
                window_visible.store(false, Ordering::SeqCst);
                let _ = ui.hide();
                let _ = slint::quit_event_loop();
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

    if !start_minimized || !tray_active {
        ui.show()?;
        window_visible.store(true, Ordering::SeqCst);
    }

    let result = slint::run_event_loop_until_quit();
    tray.shutdown();
    let _ = tx.send(WorkerCommand::Shutdown);
    let _ = worker_handle.join();
    drop(instance_guard);

    if let Ok(mut slot) = restart_exe_on_exit.lock() {
        if let Some(exe_path) = slot.take() {
            let _ = std::process::Command::new(&exe_path)
                .arg("--restarting")
                .spawn();
        }
    }

    result
}
