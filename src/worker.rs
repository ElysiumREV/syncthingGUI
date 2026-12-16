use crate::config::{
    discover_syncthing_config, normalize_base_url, save_settings, AppSettings, CloseBehavior,
};
use crate::format::{format_bytes, format_rate, format_uptime, short_device_id};
use crate::notify;
use crate::service::{self, EnvironmentCheck, ServiceStatus};
use crate::syncthing::{
    compression_from_index, compression_to_index, delete_conflict_file, folder_type_from_index,
    folder_type_to_index, versioning_type_to_index, DeviceUpdate, FolderUpdate, RateSample,
    SyncthingClient, SyncthingOptions, SyncthingSnapshot,
};
use crate::tray::{TrayController, TrayState, TrayStatus};
use crate::updater::{self, UpdateCheckResult, UpdateInfo};
use crate::{
    AppWindow, DetailConflictItem, DetailErrorItem, DetailNeedItem, DeviceItem, FolderItem,
    PendingDeviceItem, PendingFolderItem, RecentChangeItem, ShareDeviceItem, SystemLogItem,
};
use slint::{ModelRc, SharedString, VecModel, Weak};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug)]
pub enum WorkerCommand {
    RefreshNow,
    RescanFolder(String),
    RescanAll,
    PauseAllDevices,
    ResumeAllDevices,
    UpdateOptions(SyncthingOptions),
    RestartSyncthingApi,
    ClearSystemErrors,
    LoadActivity,
    OpenFolderDetails(String),
    RevertFolder(String),
    OverrideFolder(String),
    DeleteConflictFile {
        folder_id: String,
        full_path: String,
    },
    ToggleFolderPause { id: String, paused: bool },
    ToggleDevicePause { id: String, paused: bool },
    UpdateSettings(AppSettings),
    AutoDetectConfig,
    StartService,
    StopService,
    RestartService,
    SetAutostart(bool),
    SaveCloseBehavior(CloseBehavior),
    SetNotificationsEnabled(bool),
    InstallDesktopEntry,
    CheckUpdates { manual: bool },
    ApplyUpdate,
    OpenUpdateReleasePage,
    SetCheckUpdatesEnabled(bool),
    SetIncludePrereleases(bool),
    CheckEnvironment,
    RunInitialSetup { enable_autostart: bool },
    RenameLocalDevice(String),
    AddFolder {
        label: String,
        path: String,
        folder_type_idx: i32,
        share_with_all: bool,
    },
    OpenEditFolder(String),
    UpdateFolder {
        id: String,
        label: String,
        folder_type_idx: i32,
        shared_device_ids: Vec<String>,
        fs_watcher_enabled: bool,
        rescan_interval_s: u64,
        versioning_type_idx: i32,
        versioning_param: String,
        ignores_text: String,
    },
    DeleteFolder(String),
    AddDevice {
        device_id: String,
        name: String,
        share_existing_folders: bool,
    },
    OpenEditDevice(String),
    UpdateDevice {
        id: String,
        name: String,
        addresses_csv: String,
        compression_idx: i32,
        auto_accept_folders: bool,
        introducer: bool,
    },
    DeleteDevice(String),
    AcceptPendingDevice {
        id: String,
        name: String,
    },
    DismissPendingDevice(String),
    AcceptPendingFolder {
        folder_id: String,
        label: String,
        path: String,
        folder_type_idx: i32,
        offered_by_id: String,
    },
    DismissPendingFolder {
        folder_id: String,
        device_id: String,
    },
    CompleteSetup,
    StopSyncthingAndExit,
    Shutdown,
}

#[derive(Default)]
struct NotificationTracker {
    seen_pending_devices: HashSet<String>,
    seen_pending_folders: HashSet<String>,
    seen_errors: HashSet<String>,
}

impl NotificationTracker {
    fn process(&mut self, snapshot: &SyncthingSnapshot, enabled: bool) {
        let mut current_pdevs = HashSet::new();
        for pd in &snapshot.pending_devices {
            current_pdevs.insert(pd.id.clone());
            if enabled && !self.seen_pending_devices.contains(&pd.id) {
                notify::send_notification(
                    "Novo dispositivo no Syncthing",
                    &format!(
                        "{} ({}) está pedindo para se conectar.",
                        pd.name,
                        short_device_id(&pd.id)
                    ),
                    false,
                );
            }
        }
        self.seen_pending_devices = current_pdevs;

        let mut current_pfolders = HashSet::new();
        for pf in &snapshot.pending_folders {
            let key = format!("{}:{}", pf.folder_id, pf.offered_by_id);
            current_pfolders.insert(key.clone());
            if enabled && !self.seen_pending_folders.contains(&key) {
                notify::send_notification(
                    "Nova pasta compartilhada",
                    &format!(
                        "{} quer compartilhar a pasta \"{}\".",
                        pf.offered_by_name, pf.label
                    ),
                    false,
                );
            }
        }
        self.seen_pending_folders = current_pfolders;

        let mut current_errors = HashSet::new();
        for f in &snapshot.folders {
            if !f.error_message.is_empty() {
                let key = format!("folder:{}:{}", f.id, f.error_message);
                current_errors.insert(key.clone());
                if enabled && !self.seen_errors.contains(&key) {
                    notify::send_notification(
                        &format!("Erro na pasta \"{}\"", f.label),
                        &f.error_message,
                        true,
                    );
                }
            }
        }
        for err in &snapshot.system_errors {
            let key = format!("sys:{err}");
            current_errors.insert(key.clone());
            if enabled && !self.seen_errors.contains(&key) {
                notify::send_notification("Erro no Syncthing", err, true);
            }
        }
        self.seen_errors = current_errors;
    }
}

#[derive(Default)]
struct UiDiffCache {
    connected: Option<bool>,
    version: String,
    local_id: String,
    full_id: String,
    uptime: String,
    down_rate: String,
    up_rate: String,
    total_traffic: String,
    bandwidth_summary: String,
    connected_devices: i32,
    all_devices_paused: bool,
    folders: Vec<FolderItem>,
    devices: Vec<DeviceItem>,
    pending_devices: Vec<PendingDeviceItem>,
    pending_folders: Vec<PendingFolderItem>,
}

struct WorkerState {
    settings: AppSettings,
    client: SyncthingClient,
    prev_sample: Option<RateSample>,
    last_snapshot: Option<SyncthingSnapshot>,
    cached_version: Option<String>,
    last_service_status: Option<ServiceStatus>,
    last_service_check: Option<Instant>,
    ui_cache: UiDiffCache,
    bandwidth_synced_once: bool,
    notifier: NotificationTracker,
    tray: Arc<TrayController>,
    window_visible: Arc<AtomicBool>,
    pending_update: Arc<Mutex<Option<UpdateInfo>>>,
    update_busy: Arc<AtomicBool>,
    last_notified_update_tag: Arc<Mutex<Option<String>>>,
    last_update_check: Option<Instant>,
    restart_exe_on_exit: Arc<Mutex<Option<PathBuf>>>,
}

pub fn spawn_worker(
    ui_weak: Weak<AppWindow>,
    initial_settings: AppSettings,
    initial_notice: Option<String>,
    tray: Arc<TrayController>,
    window_visible: Arc<AtomicBool>,
    restart_exe_on_exit: Arc<Mutex<Option<PathBuf>>>,
) -> (Sender<WorkerCommand>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<WorkerCommand>();

    let handle = thread::spawn(move || {
        worker_loop(
            ui_weak,
            rx,
            initial_settings,
            initial_notice,
            tray,
            window_visible,
            restart_exe_on_exit,
        );
    });

    (tx, handle)
}

fn worker_loop(
    ui_weak: Weak<AppWindow>,
    rx: Receiver<WorkerCommand>,
    initial_settings: AppSettings,
    initial_notice: Option<String>,
    tray: Arc<TrayController>,
    window_visible: Arc<AtomicBool>,
    restart_exe_on_exit: Arc<Mutex<Option<PathBuf>>>,
) {
    let client = SyncthingClient::new(&initial_settings);
    let mut state = WorkerState {
        settings: initial_settings,
        client,
        prev_sample: None,
        last_snapshot: None,
        cached_version: None,
        last_service_status: None,
        last_service_check: None,
        ui_cache: UiDiffCache::default(),
        bandwidth_synced_once: false,
        notifier: NotificationTracker::default(),
        tray,
        window_visible,
        pending_update: Arc::new(Mutex::new(None)),
        update_busy: Arc::new(AtomicBool::new(false)),
        last_notified_update_tag: Arc::new(Mutex::new(None)),
        last_update_check: None,
        restart_exe_on_exit,
    };

    if let Some(notice) = initial_notice {
        push_notice(&ui_weak, notice);
    }

    push_env_check(&ui_weak, &mut state, service::check_environment());
    poll_once(&ui_weak, &mut state, true);

    if state.settings.check_updates_enabled {
        state.last_update_check = Some(Instant::now());
        spawn_update_check(&ui_weak, &state, false, Duration::from_secs(3));
    }

    loop {
        let base_secs = state.settings.poll_interval_secs.clamp(1, 60);
        let effective_secs = if state.window_visible.load(Ordering::Relaxed) {
            base_secs
        } else {
            base_secs.saturating_mul(4).clamp(8, 60)
        };
        let wait = Duration::from_secs(effective_secs);
        match rx.recv_timeout(wait) {
            Ok(cmd) => match cmd {
                WorkerCommand::Shutdown => break,
                WorkerCommand::RefreshNow => {
                    poll_once(&ui_weak, &mut state, true);
                }
                WorkerCommand::RescanFolder(id) => match state.client.rescan_folder(&id) {
                    Ok(()) => {
                        push_notice(&ui_weak, "Escaneamento iniciado.".to_string());
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::RescanAll => match state.client.rescan_all() {
                    Ok(()) => {
                        push_notice(
                            &ui_weak,
                            "Escaneamento de todas as pastas iniciado.".to_string(),
                        );
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::PauseAllDevices => match state.client.pause_all_devices() {
                    Ok(()) => {
                        push_notice(&ui_weak, "Todos os dispositivos pausados.".to_string());
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::ResumeAllDevices => match state.client.resume_all_devices() {
                    Ok(()) => {
                        push_notice(&ui_weak, "Todos os dispositivos retomados.".to_string());
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::UpdateOptions(opts) => match state.client.update_options(&opts) {
                    Ok(()) => {
                        state.bandwidth_synced_once = false;
                        push_notice(
                            &ui_weak,
                            "Opções do Syncthing atualizadas com sucesso.".to_string(),
                        );
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::RestartSyncthingApi => match state.client.restart_syncthing() {
                    Ok(()) => {
                        state.prev_sample = None;
                        state.cached_version = None;
                        push_notice(&ui_weak, "Reiniciando o Syncthing...".to_string());
                        thread::sleep(Duration::from_millis(900));
                        poll_once(&ui_weak, &mut state, true);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::ClearSystemErrors => match state.client.clear_system_errors() {
                    Ok(()) => {
                        push_notice(&ui_weak, "Erros do sistema limpos.".to_string());
                        let _ = ui_weak.upgrade_in_event_loop(|ui| {
                            ui.set_banner_error("".into());
                        });
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::LoadActivity => {
                    load_and_push_activity(&ui_weak, &state);
                }
                WorkerCommand::OpenFolderDetails(folder_id) => {
                    load_and_push_folder_details(&ui_weak, &state, &folder_id);
                }
                WorkerCommand::RevertFolder(folder_id) => {
                    match state.client.revert_folder(&folder_id) {
                        Ok(()) => {
                            push_notice(&ui_weak, "Alterações locais revertidas.".to_string());
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::OverrideFolder(folder_id) => {
                    match state.client.override_folder(&folder_id) {
                        Ok(()) => {
                            push_notice(
                                &ui_weak,
                                "Alterações locais enviadas (Sobrescrever).".to_string(),
                            );
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::DeleteConflictFile {
                    folder_id,
                    full_path,
                } => match delete_conflict_file(&PathBuf::from(&full_path)) {
                    Ok(()) => {
                        push_notice(&ui_weak, "Arquivo de conflito removido.".to_string());
                        load_and_push_folder_details(&ui_weak, &state, &folder_id);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::ToggleFolderPause { id, paused } => {
                    match state.client.set_folder_paused(&id, paused) {
                        Ok(()) => {
                            let msg = if paused {
                                "Pasta pausada."
                            } else {
                                "Pasta retomada."
                            };
                            push_notice(&ui_weak, msg.to_string());
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::ToggleDevicePause { id, paused } => {
                    match state.client.set_device_paused(&id, paused) {
                        Ok(()) => {
                            let msg = if paused {
                                "Dispositivo pausado."
                            } else {
                                "Dispositivo retomado."
                            };
                            push_notice(&ui_weak, msg.to_string());
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::UpdateSettings(mut new_settings) => {
                    new_settings.base_url = normalize_base_url(&new_settings.base_url);
                    new_settings.poll_interval_secs = new_settings.poll_interval_secs.clamp(1, 60);
                    new_settings.setup_completed = state.settings.setup_completed;
                    state.settings = new_settings;
                    state.client = SyncthingClient::new(&state.settings);
                    state.prev_sample = None;

                    match save_settings(&state.settings) {
                        Ok(()) => push_notice(&ui_weak, "Configurações salvas.".to_string()),
                        Err(err) => push_error(&ui_weak, err),
                    }
                    sync_settings_to_ui(&ui_weak, &state.settings);
                    poll_once(&ui_weak, &mut state, false);
                }
                WorkerCommand::AutoDetectConfig => {
                    if let Some(discovered) = discover_syncthing_config() {
                        state.settings.base_url = discovered.base_url;
                        state.settings.api_key = discovered.api_key;
                        state.client = SyncthingClient::new(&state.settings);
                        state.prev_sample = None;

                        let _ = save_settings(&state.settings);
                        sync_settings_to_ui(&ui_weak, &state.settings);
                        push_notice(
                            &ui_weak,
                            format!("Detectado em {}", discovered.source_path.display()),
                        );
                        poll_once(&ui_weak, &mut state, false);
                    } else {
                        push_error(
                            &ui_weak,
                            "Não foi possível encontrar o config.xml do Syncthing automaticamente."
                                .to_string(),
                        );
                    }
                }
                WorkerCommand::StartService => {
                    set_service_busy(&ui_weak, true);
                    match service::start_syncthing_daemon() {
                        Ok(()) => {
                            push_notice(&ui_weak, "Syncthing iniciado. Conectando...".to_string());
                            push_service_status(&ui_weak, &mut state, service::query_status());
                            thread::sleep(Duration::from_millis(800));
                            if state.settings.api_key.trim().is_empty() {
                                if let Some(discovered) = discover_syncthing_config() {
                                    state.settings.base_url = discovered.base_url;
                                    state.settings.api_key = discovered.api_key;
                                    state.client = SyncthingClient::new(&state.settings);
                                    let _ = save_settings(&state.settings);
                                    sync_settings_to_ui(&ui_weak, &state.settings);
                                }
                            }
                            poll_once(&ui_weak, &mut state, true);
                        }
                        Err(err) => {
                            push_error(&ui_weak, err);
                            push_service_status(&ui_weak, &mut state, service::query_status());
                        }
                    }
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::StopService => {
                    set_service_busy(&ui_weak, true);
                    match service::stop_service() {
                        Ok(()) => {
                            state.prev_sample = None;
                            state.cached_version = None;
                            push_notice(
                                &ui_weak,
                                "Serviço syncthing parado via systemd.".to_string(),
                            );
                            poll_once(&ui_weak, &mut state, true);
                        }
                        Err(err) => {
                            push_error(&ui_weak, err);
                            push_service_status(&ui_weak, &mut state, service::query_status());
                        }
                    }
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::RestartService => {
                    set_service_busy(&ui_weak, true);
                    match service::restart_service() {
                        Ok(()) => {
                            state.prev_sample = None;
                            state.cached_version = None;
                            push_notice(
                                &ui_weak,
                                "Serviço syncthing reiniciado via systemd.".to_string(),
                            );
                            push_service_status(&ui_weak, &mut state, service::query_status());
                            thread::sleep(Duration::from_millis(800));
                            poll_once(&ui_weak, &mut state, true);
                        }
                        Err(err) => {
                            push_error(&ui_weak, err);
                            push_service_status(&ui_weak, &mut state, service::query_status());
                        }
                    }
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::SetAutostart(enabled) => {
                    set_service_busy(&ui_weak, true);
                    match service::set_autostart(enabled) {
                        Ok(()) => {
                            let msg = if enabled {
                                "Syncthing habilitado para iniciar com o usuário (systemd)."
                            } else {
                                "Inicialização automática com o usuário desabilitada (systemd)."
                            };
                            push_notice(&ui_weak, msg.to_string());
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                    push_service_status(&ui_weak, &mut state, service::query_status());
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::SaveCloseBehavior(behavior) => {
                    state.settings.close_behavior = behavior;
                    let _ = save_settings(&state.settings);
                    sync_settings_to_ui(&ui_weak, &state.settings);
                }
                WorkerCommand::SetNotificationsEnabled(enabled) => {
                    state.settings.notifications_enabled = enabled;
                    let _ = save_settings(&state.settings);
                    sync_settings_to_ui(&ui_weak, &state.settings);
                }
                WorkerCommand::InstallDesktopEntry => match notify::install_linux_desktop_entry() {
                    Ok(msg) => {
                        push_notice(&ui_weak, msg);
                        let installed = notify::desktop_entry_installed();
                        let (can_self_update, exe_path) = updater::current_exe_info();
                        let exe_str = exe_path.to_string_lossy().to_string();
                        let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                            ui.set_desktop_entry_installed(installed);
                            ui.set_update_can_self_update(can_self_update);
                            ui.set_app_exe_path(exe_str.into());
                        });
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::CheckUpdates { manual } => {
                    state.last_update_check = Some(Instant::now());
                    spawn_update_check(&ui_weak, &state, manual, Duration::ZERO);
                }
                WorkerCommand::ApplyUpdate => {
                    spawn_update_apply(&ui_weak, &state);
                }
                WorkerCommand::OpenUpdateReleasePage => {
                    let url = state
                        .pending_update
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|u| u.release_url.clone()))
                        .unwrap_or_else(|| updater::RELEASES_PAGE_URL.to_string());
                    thread::spawn(move || {
                        let _ = open::that_detached(&url);
                    });
                }
                WorkerCommand::SetCheckUpdatesEnabled(enabled) => {
                    state.settings.check_updates_enabled = enabled;
                    let _ = save_settings(&state.settings);
                    sync_settings_to_ui(&ui_weak, &state.settings);
                }
                WorkerCommand::SetIncludePrereleases(enabled) => {
                    state.settings.include_prereleases = enabled;
                    let _ = save_settings(&state.settings);
                    sync_settings_to_ui(&ui_weak, &state.settings);
                }
                WorkerCommand::CheckEnvironment => {
                    push_env_check(&ui_weak, &mut state, service::check_environment());
                    poll_once(&ui_weak, &mut state, true);
                }
                WorkerCommand::RunInitialSetup { enable_autostart } => {
                    run_initial_setup(&ui_weak, &mut state, enable_autostart);
                }
                WorkerCommand::RenameLocalDevice(new_name) => {
                    set_wizard_feedback(&ui_weak, String::new(), String::new());
                    match state.client.rename_local_device(&new_name) {
                        Ok(()) => {
                            let msg =
                                format!("Nome deste dispositivo atualizado para \"{new_name}\".");
                            set_wizard_feedback(&ui_weak, msg.clone(), String::new());
                            push_notice(&ui_weak, msg);
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => {
                            set_wizard_feedback(&ui_weak, String::new(), err.clone());
                            push_error(&ui_weak, err);
                        }
                    }
                }
                WorkerCommand::AddFolder {
                    label,
                    path,
                    folder_type_idx,
                    share_with_all,
                } => {
                    set_wizard_feedback(&ui_weak, String::new(), String::new());
                    let ftype = folder_type_from_index(folder_type_idx);
                    match state
                        .client
                        .add_folder(&label, &path, ftype, share_with_all)
                    {
                        Ok(folder_id) => {
                            let msg = format!("Pasta \"{label}\" ({folder_id}) adicionada!");
                            set_wizard_feedback(&ui_weak, msg.clone(), String::new());
                            push_notice(&ui_weak, msg);
                            let _ = ui_weak.upgrade_in_event_loop(|ui| {
                                ui.set_new_folder_label("".into());
                                ui.set_show_add_folder(false);
                            });
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => {
                            set_wizard_feedback(&ui_weak, String::new(), err.clone());
                            push_error(&ui_weak, err);
                        }
                    }
                }
                WorkerCommand::OpenEditFolder(folder_id) => {
                    if let Some(snap) = &state.last_snapshot {
                        if let Some(folder) = snap.folders.iter().find(|f| f.id == folder_id) {
                            let id = folder.id.clone();
                            let label = folder.label.clone();
                            let path = folder.path.clone();
                            let type_idx = folder_type_to_index(&folder.folder_type_raw);
                            let watcher = folder.fs_watcher_enabled;
                            let rescan_s = folder.rescan_interval_s.to_string();
                            let ver_idx = versioning_type_to_index(&folder.versioning_type);
                            let ver_param = folder.versioning_param.clone();
                            let ignores = state
                                .client
                                .get_folder_ignores(&folder.id)
                                .unwrap_or_default();
                            let share_items: Vec<ShareDeviceItem> = snap
                                .devices
                                .iter()
                                .map(|d| ShareDeviceItem {
                                    short_id: SharedString::from(short_device_id(&d.id)),
                                    shared: folder.shared_device_ids.contains(&d.id),
                                    id: SharedString::from(d.id.clone()),
                                    name: SharedString::from(d.name.clone()),
                                })
                                .collect();

                            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                                ui.set_edit_folder_tab(0);
                                ui.set_edit_folder_id(id.into());
                                ui.set_edit_folder_label(label.into());
                                ui.set_edit_folder_path(path.into());
                                ui.set_edit_folder_type(type_idx);
                                ui.set_edit_folder_watcher(watcher);
                                ui.set_edit_folder_rescan_secs(rescan_s.into());
                                ui.set_edit_folder_versioning_type(ver_idx);
                                ui.set_edit_folder_versioning_param(ver_param.into());
                                ui.set_edit_folder_ignores(ignores.into());
                                ui.set_edit_folder_share_devices(ModelRc::from(Rc::new(
                                    VecModel::from(share_items),
                                )));
                                ui.set_confirm_delete_folder(false);
                                ui.set_show_edit_folder(true);
                            });
                        }
                    }
                }
                WorkerCommand::UpdateFolder {
                    id,
                    label,
                    folder_type_idx,
                    shared_device_ids,
                    fs_watcher_enabled,
                    rescan_interval_s,
                    versioning_type_idx,
                    versioning_param,
                    ignores_text,
                } => {
                    let update = FolderUpdate {
                        id: id.clone(),
                        label: label.clone(),
                        folder_type: folder_type_from_index(folder_type_idx).to_string(),
                        shared_device_ids,
                        fs_watcher_enabled,
                        rescan_interval_s,
                        versioning_type_idx,
                        versioning_param,
                    };
                    match state.client.update_folder(&update) {
                        Ok(()) => {
                            if let Err(err) = state.client.set_folder_ignores(&id, &ignores_text) {
                                push_error(
                                    &ui_weak,
                                    format!("Pasta salva, mas falha ao gravar .stignore: {err}"),
                                );
                            } else {
                                push_notice(&ui_weak, format!("Pasta \"{label}\" atualizada."));
                            }
                            let _ = ui_weak.upgrade_in_event_loop(|ui| {
                                ui.set_show_edit_folder(false);
                                ui.set_confirm_delete_folder(false);
                            });
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::DeleteFolder(id) => match state.client.delete_folder(&id) {
                    Ok(()) => {
                        push_notice(
                            &ui_weak,
                            "Pasta removida do Syncthing (arquivos locais preservados)."
                                .to_string(),
                        );
                        let _ = ui_weak.upgrade_in_event_loop(|ui| {
                            ui.set_show_edit_folder(false);
                            ui.set_confirm_delete_folder(false);
                        });
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::AddDevice {
                    device_id,
                    name,
                    share_existing_folders,
                } => {
                    set_wizard_feedback(&ui_weak, String::new(), String::new());
                    match state
                        .client
                        .add_device(&device_id, &name, share_existing_folders)
                    {
                        Ok(()) => {
                            let display = if name.trim().is_empty() {
                                short_device_id(&device_id)
                            } else {
                                name.trim().to_string()
                            };
                            let msg = format!("Dispositivo \"{display}\" adicionado!");
                            set_wizard_feedback(&ui_weak, msg.clone(), String::new());
                            push_notice(&ui_weak, msg);
                            let _ = ui_weak.upgrade_in_event_loop(|ui| {
                                ui.set_new_device_id("".into());
                                ui.set_new_device_name("".into());
                                ui.set_show_add_device(false);
                            });
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => {
                            set_wizard_feedback(&ui_weak, String::new(), err.clone());
                            push_error(&ui_weak, err);
                        }
                    }
                }
                WorkerCommand::OpenEditDevice(device_id) => {
                    if let Some(snap) = &state.last_snapshot {
                        if let Some(dev) = snap.devices.iter().find(|d| d.id == device_id) {
                            let id = dev.id.clone();
                            let name = dev.name.clone();
                            let addrs = dev.addresses.join(", ");
                            let comp_idx = compression_to_index(&dev.compression);
                            let auto_accept = dev.auto_accept_folders;
                            let introducer = dev.introducer;

                            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                                ui.set_edit_device_id(id.into());
                                ui.set_edit_device_name(name.into());
                                ui.set_edit_device_addresses(addrs.into());
                                ui.set_edit_device_compression(comp_idx);
                                ui.set_edit_device_auto_accept(auto_accept);
                                ui.set_edit_device_introducer(introducer);
                                ui.set_confirm_delete_device(false);
                                ui.set_show_edit_device(true);
                            });
                        }
                    }
                }
                WorkerCommand::UpdateDevice {
                    id,
                    name,
                    addresses_csv,
                    compression_idx,
                    auto_accept_folders,
                    introducer,
                } => {
                    let addresses: Vec<String> = addresses_csv
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let update = DeviceUpdate {
                        id,
                        name: name.clone(),
                        addresses,
                        compression: compression_from_index(compression_idx).to_string(),
                        auto_accept_folders,
                        introducer,
                    };
                    match state.client.update_device(&update) {
                        Ok(()) => {
                            push_notice(&ui_weak, format!("Dispositivo \"{name}\" atualizado."));
                            let _ = ui_weak.upgrade_in_event_loop(|ui| {
                                ui.set_show_edit_device(false);
                                ui.set_confirm_delete_device(false);
                            });
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::DeleteDevice(id) => match state.client.delete_device(&id) {
                    Ok(()) => {
                        push_notice(&ui_weak, "Dispositivo removido do Syncthing.".to_string());
                        let _ = ui_weak.upgrade_in_event_loop(|ui| {
                            ui.set_show_edit_device(false);
                            ui.set_confirm_delete_device(false);
                        });
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::AcceptPendingDevice { id, name } => {
                    match state.client.add_device(&id, &name, false) {
                        Ok(()) => {
                            push_notice(
                                &ui_weak,
                                format!("Dispositivo \"{name}\" aceito e adicionado!"),
                            );
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::DismissPendingDevice(id) => {
                    match state.client.dismiss_pending_device(&id) {
                        Ok(()) => {
                            push_notice(&ui_weak, "Solicitação de dispositivo recusada.".to_string());
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::AcceptPendingFolder {
                    folder_id,
                    label,
                    path,
                    folder_type_idx,
                    offered_by_id,
                } => {
                    let ftype = folder_type_from_index(folder_type_idx);
                    match state.client.accept_pending_folder(
                        &folder_id,
                        &label,
                        &path,
                        ftype,
                        &offered_by_id,
                    ) {
                        Ok(()) => {
                            push_notice(
                                &ui_weak,
                                format!("Pasta \"{label}\" aceita e compartilhada!"),
                            );
                            let _ = ui_weak.upgrade_in_event_loop(|ui| {
                                ui.set_show_accept_folder(false);
                            });
                            poll_once(&ui_weak, &mut state, false);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::DismissPendingFolder {
                    folder_id,
                    device_id,
                } => match state.client.dismiss_pending_folder(&folder_id, &device_id) {
                    Ok(()) => {
                        push_notice(
                            &ui_weak,
                            "Convite de pasta compartilhada recusado.".to_string(),
                        );
                        poll_once(&ui_weak, &mut state, false);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::CompleteSetup => {
                    state.settings.setup_completed = true;
                    let _ = save_settings(&state.settings);
                    let _ = ui_weak.upgrade_in_event_loop(|ui| {
                        ui.set_show_setup_wizard(false);
                    });
                    poll_once(&ui_weak, &mut state, false);
                }
                WorkerCommand::StopSyncthingAndExit => {
                    let svc = service::query_status();
                    if svc.available && svc.active {
                        let _ = service::stop_service();
                    } else {
                        let _ = state.client.shutdown();
                    }

                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                    break;
                }
            },
            Err(RecvTimeoutError::Timeout) => {
                poll_once(&ui_weak, &mut state, false);
                if state.settings.check_updates_enabled {
                    let due = state
                        .last_update_check
                        .map(|t| t.elapsed() >= UPDATE_CHECK_INTERVAL)
                        .unwrap_or(true);
                    if due {
                        state.last_update_check = Some(Instant::now());
                        spawn_update_check(&ui_weak, &state, false, Duration::ZERO);
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn run_initial_setup(ui_weak: &Weak<AppWindow>, state: &mut WorkerState, enable_autostart: bool) {
    set_wizard_busy(ui_weak, true);
    set_wizard_feedback(
        ui_weak,
        "Verificando instalação do Syncthing...".to_string(),
        String::new(),
    );

    let mut env = service::check_environment();
    push_env_check(ui_weak, state, env.clone());

    if !env.binary_installed {
        set_wizard_feedback(
            ui_weak,
            String::new(),
            format!("Syncthing não encontrado. {}", service::install_hint_text()),
        );
        set_wizard_busy(ui_weak, false);
        return;
    }

    if !env.config_exists {
        set_wizard_feedback(
            ui_weak,
            "Gerando config.xml, certificado e API Key (syncthing generate)...".to_string(),
            String::new(),
        );
        if let Err(err) = service::generate_initial_config() {
            set_wizard_feedback(ui_weak, String::new(), err);
            set_wizard_busy(ui_weak, false);
            return;
        }
    }

    if let Some(discovered) = discover_syncthing_config() {
        state.settings.base_url = discovered.base_url;
        state.settings.api_key = discovered.api_key;
        state.client = SyncthingClient::new(&state.settings);
        let _ = save_settings(&state.settings);
        sync_settings_to_ui(ui_weak, &state.settings);
    }

    env = service::check_environment();
    if env.service.available && enable_autostart && !env.service.enabled {
        set_wizard_feedback(
            ui_weak,
            "Habilitando inicialização automática no systemd --user...".to_string(),
            String::new(),
        );
        if let Err(err) = service::set_autostart(true) {
            set_wizard_feedback(ui_weak, String::new(), err);
            set_wizard_busy(ui_weak, false);
            return;
        }
    }

    let already_connected = state
        .client
        .fetch_snapshot(None, state.cached_version.as_deref())
        .is_ok();
    if !already_connected {
        set_wizard_feedback(
            ui_weak,
            if env.service.available {
                "Iniciando syncthing.service via systemd --user...".to_string()
            } else {
                "Iniciando o serviço do Syncthing em segundo plano...".to_string()
            },
            String::new(),
        );
        if let Err(err) = service::start_syncthing_daemon() {
            set_wizard_feedback(ui_weak, String::new(), err);
            set_wizard_busy(ui_weak, false);
            return;
        }
    }

    let mut connected_ok = false;
    for attempt in 0..8 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(500));
        }
        if state.settings.api_key.trim().is_empty() {
            if let Some(discovered) = discover_syncthing_config() {
                state.settings.base_url = discovered.base_url;
                state.settings.api_key = discovered.api_key;
                state.client = SyncthingClient::new(&state.settings);
                let _ = save_settings(&state.settings);
                sync_settings_to_ui(ui_weak, &state.settings);
            }
        }
        if let Ok((snapshot, sample)) = state
            .client
            .fetch_snapshot(state.prev_sample.as_ref(), state.cached_version.as_deref())
        {
            let svc = service::query_status();
            state.cached_version = Some(snapshot.version.clone());
            state.prev_sample = Some(sample);
            state.last_snapshot = Some(snapshot.clone());
            update_tray_from_snapshot(&state.tray, &snapshot, &svc);
            let sync_bw = !state.bandwidth_synced_once;
            state.bandwidth_synced_once = true;
            apply_snapshot(ui_weak, &mut state.ui_cache, snapshot, sync_bw);
            connected_ok = true;
            break;
        }
    }

    push_env_check(ui_weak, state, service::check_environment());

    if connected_ok {
        set_wizard_feedback(
            ui_weak,
            "Syncthing inicializado e conectado com sucesso!".to_string(),
            String::new(),
        );
        let _ = ui_weak.upgrade_in_event_loop(|ui| {
            if ui.get_wizard_step() == 0 {
                ui.set_wizard_step(1);
            }
        });
    } else {
        set_wizard_feedback(
            ui_weak,
            String::new(),
            "O serviço foi iniciado, mas a API ainda não respondeu. Tente clicar em Verificar novamente em alguns segundos.".to_string(),
        );
    }

    set_wizard_busy(ui_weak, false);
}

fn poll_once(ui_weak: &Weak<AppWindow>, state: &mut WorkerState, force_service_check: bool) {
    let was_connected = state.ui_cache.connected.unwrap_or(false);
    let service_stale = state
        .last_service_check
        .map(|t| t.elapsed() >= Duration::from_secs(15))
        .unwrap_or(true);

    let svc_status = if force_service_check || !was_connected || service_stale {
        let status = service::query_status();
        state.last_service_check = Some(Instant::now());
        push_service_status(ui_weak, state, status.clone());
        status
    } else {
        state.last_service_status.clone().unwrap_or_default()
    };

    match state
        .client
        .fetch_snapshot(state.prev_sample.as_ref(), state.cached_version.as_deref())
    {
        Ok((snapshot, sample)) => {
            if !snapshot.version.is_empty() {
                state.cached_version = Some(snapshot.version.clone());
            }
            state.prev_sample = Some(sample);
            state
                .notifier
                .process(&snapshot, state.settings.notifications_enabled);
            update_tray_from_snapshot(&state.tray, &snapshot, &svc_status);
            state.last_snapshot = Some(snapshot.clone());
            let sync_bw = !state.bandwidth_synced_once;
            state.bandwidth_synced_once = true;
            apply_snapshot(ui_weak, &mut state.ui_cache, snapshot, sync_bw);
        }
        Err(err) => {
            state.prev_sample = None;
            state.cached_version = None;
            let svc_now = if !force_service_check && was_connected {
                let status = service::query_status();
                state.last_service_check = Some(Instant::now());
                push_service_status(ui_weak, state, status.clone());
                status
            } else {
                svc_status
            };
            state.tray.update(TrayState {
                status: TrayStatus::Offline,
                summary: "Syncthing · Offline".to_string(),
                connected: false,
                all_paused: false,
                service_available: svc_now.available,
                service_active: svc_now.active,
            });
            let changed_to_offline = state.ui_cache.connected != Some(false);
            state.ui_cache.connected = Some(false);
            state.ui_cache.down_rate = "0 B/s".to_string();
            state.ui_cache.up_rate = "0 B/s".to_string();
            if changed_to_offline || state.window_visible.load(Ordering::Relaxed) {
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_connected() {
                        ui.set_connected(false);
                    }
                    if ui.get_down_rate_text() != "0 B/s" {
                        ui.set_down_rate_text("0 B/s".into());
                    }
                    if ui.get_up_rate_text() != "0 B/s" {
                        ui.set_up_rate_text("0 B/s".into());
                    }
                    if ui.get_banner_error().as_str() != err {
                        ui.set_banner_error(err.into());
                    }
                });
            }
        }
    }
}

fn update_tray_from_snapshot(
    tray: &TrayController,
    snapshot: &SyncthingSnapshot,
    svc: &ServiceStatus,
) {
    let has_error = !snapshot.system_errors.is_empty()
        || snapshot.folders.iter().any(|f| f.state_tone == 3);
    let has_pending = !snapshot.pending_devices.is_empty() || !snapshot.pending_folders.is_empty();
    let is_syncing = snapshot.folders.iter().any(|f| f.state_tone == 1);
    let connected_devs = snapshot.devices.iter().filter(|d| d.connected).count();

    let (status, summary) = if has_error {
        (TrayStatus::Error, "Syncthing · Erro de sincronização".to_string())
    } else if has_pending {
        let total = snapshot.pending_devices.len() + snapshot.pending_folders.len();
        (
            TrayStatus::Pending,
            format!("Syncthing · {total} pedido(s) pendente(s)"),
        )
    } else if is_syncing {
        (
            TrayStatus::Syncing,
            format!(
                "Sincronizando · ↓ {} · ↑ {}",
                format_rate(snapshot.down_rate_bps),
                format_rate(snapshot.up_rate_bps)
            ),
        )
    } else {
        (
            TrayStatus::Synced,
            format!(
                "Sincronizado · {}/{} dispositivos",
                connected_devs,
                snapshot.devices.len()
            ),
        )
    };

    let all_paused = !snapshot.devices.is_empty() && snapshot.devices.iter().all(|d| d.paused);

    tray.update(TrayState {
        status,
        summary,
        connected: true,
        all_paused,
        service_available: svc.available,
        service_active: svc.active,
    });
}

fn load_and_push_activity(ui_weak: &Weak<AppWindow>, state: &WorkerState) {
    let _ = ui_weak.upgrade_in_event_loop(|ui| {
        ui.set_activity_loading(true);
    });

    let changes = state.client.fetch_recent_changes().unwrap_or_default();
    let logs = state.client.fetch_system_logs().unwrap_or_default();

    let change_items: Vec<RecentChangeItem> = changes
        .into_iter()
        .map(|c| RecentChangeItem {
            time: SharedString::from(c.time),
            folder: SharedString::from(c.folder_label),
            action: SharedString::from(c.action),
            path: SharedString::from(c.path),
        })
        .collect();

    let log_items: Vec<SystemLogItem> = logs
        .into_iter()
        .map(|l| SystemLogItem {
            when: SharedString::from(l.when),
            message: SharedString::from(l.message),
        })
        .collect();

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_recent_changes(ModelRc::from(Rc::new(VecModel::from(change_items))));
        ui.set_system_logs(ModelRc::from(Rc::new(VecModel::from(log_items))));
        ui.set_activity_loading(false);
    });
}

fn load_and_push_folder_details(ui_weak: &Weak<AppWindow>, state: &WorkerState, folder_id: &str) {
    let Some(snap) = &state.last_snapshot else {
        return;
    };
    let Some(folder) = snap.folders.iter().find(|f| f.id == folder_id) else {
        return;
    };

    let _ = ui_weak.upgrade_in_event_loop(|ui| {
        ui.set_details_loading(true);
        ui.set_show_folder_details(true);
    });

    match state
        .client
        .fetch_folder_details(&folder.id, &folder.label, &folder.path)
    {
        Ok(details) => {
            let need_items: Vec<DetailNeedItem> = details
                .needed_files
                .into_iter()
                .map(|n| DetailNeedItem {
                    name: SharedString::from(n.name),
                    size_text: SharedString::from(format_bytes(n.size)),
                    stage: SharedString::from(n.stage),
                })
                .collect();

            let err_items: Vec<DetailErrorItem> = details
                .file_errors
                .into_iter()
                .map(|e| DetailErrorItem {
                    path: SharedString::from(e.path),
                    error: SharedString::from(e.error),
                })
                .collect();

            let conflict_items: Vec<DetailConflictItem> = details
                .conflicts
                .into_iter()
                .map(|c| DetailConflictItem {
                    relative_path: SharedString::from(c.relative_path),
                    full_path: SharedString::from(c.full_path.to_string_lossy().to_string()),
                    size_text: SharedString::from(format_bytes(c.size)),
                })
                .collect();

            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                ui.set_details_folder_id(details.folder_id.into());
                ui.set_details_folder_label(details.label.into());
                ui.set_details_folder_path(details.path.into());
                ui.set_details_last_file(details.last_file_summary.into());
                ui.set_details_needed(ModelRc::from(Rc::new(VecModel::from(need_items))));
                ui.set_details_errors(ModelRc::from(Rc::new(VecModel::from(err_items))));
                ui.set_details_conflicts(ModelRc::from(Rc::new(VecModel::from(conflict_items))));
                ui.set_details_loading(false);
            });
        }
        Err(err) => {
            let _ = ui_weak.upgrade_in_event_loop(|ui| {
                ui.set_details_loading(false);
            });
            push_error(ui_weak, err);
        }
    }
}

fn push_env_check(ui_weak: &Weak<AppWindow>, state: &mut WorkerState, env: EnvironmentCheck) {
    let binary_ok = env.binary_installed;
    let binary_ver = env.binary_version;
    let config_ok = env.config_exists;
    let config_path = env.config_path;
    let hint = service::install_hint_text().to_string();

    state.last_service_check = Some(Instant::now());
    push_service_status(ui_weak, state, env.service);

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_env_binary_ok(binary_ok);
        ui.set_env_binary_version(binary_ver.into());
        ui.set_env_config_ok(config_ok);
        ui.set_env_config_path(config_path.into());
        ui.set_env_install_hint(hint.into());
    });
}

fn push_service_status(ui_weak: &Weak<AppWindow>, state: &mut WorkerState, status: ServiceStatus) {
    if state.last_service_status.as_ref() == Some(&status) {
        return;
    }
    state.last_service_status = Some(status.clone());

    let available = status.available;
    let active = status.active;
    let enabled = status.enabled;
    let label = status.state_label().to_string();

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_service_available(available);
        ui.set_service_active(active);
        ui.set_service_enabled(enabled);
        ui.set_service_status_text(label.into());
    });
}

fn set_service_busy(ui_weak: &Weak<AppWindow>, busy: bool) {
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_service_busy(busy);
    });
}

fn set_wizard_busy(ui_weak: &Weak<AppWindow>, busy: bool) {
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_wizard_busy(busy);
    });
}

fn set_wizard_feedback(ui_weak: &Weak<AppWindow>, info: String, error: String) {
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_wizard_info(info.into());
        ui.set_wizard_error(error.into());
    });
}

fn apply_snapshot(
    ui_weak: &Weak<AppWindow>,
    cache: &mut UiDiffCache,
    snapshot: SyncthingSnapshot,
    sync_bw_inputs: bool,
) {
    let connected_devices = snapshot.devices.iter().filter(|d| d.connected).count() as i32;
    let all_devices_paused =
        !snapshot.devices.is_empty() && snapshot.devices.iter().all(|d| d.paused);
    let max_recv = snapshot.options.max_recv_kbps;
    let max_send = snapshot.options.max_send_kbps;
    let syncthing_opts = snapshot.options;
    let bw_summary = format!(
        "Ativo no Syncthing: ↓ {}  ·  ↑ {}",
        if max_recv <= 0 {
            "Ilimitado".to_string()
        } else {
            format!("{max_recv} KiB/s")
        },
        if max_send <= 0 {
            "Ilimitado".to_string()
        } else {
            format!("{max_send} KiB/s")
        }
    );
    let version = snapshot.version;
    let full_id = snapshot.my_id;
    let local_id = short_device_id(&full_id);
    let my_device_name = snapshot.my_device_name;
    let uptime = format_uptime(snapshot.uptime_secs);
    let down_rate = format_rate(snapshot.down_rate_bps);
    let up_rate = format_rate(snapshot.up_rate_bps);
    let total_traffic = format!(
        "Sessão: ↓ {}  ↑ {}",
        format_bytes(snapshot.total_in_bytes),
        format_bytes(snapshot.total_out_bytes)
    );
    let sys_error = snapshot
        .system_errors
        .into_iter()
        .last()
        .unwrap_or_default();

    let folder_items: Vec<FolderItem> = snapshot
        .folders
        .into_iter()
        .map(|f| {
            let shared_n = f.shared_device_ids.len();
            let shared_suffix = match shared_n {
                0 => "somente local".to_string(),
                1 => "1 dispositivo".to_string(),
                n => format!("{n} dispositivos"),
            };

            let stats_text = if f.paused {
                format!("Sincronização pausada · {shared_suffix}")
            } else {
                format!(
                    "{} arquivos · {} · {shared_suffix}",
                    f.global_files,
                    format_bytes(f.global_bytes)
                )
            };

            let need_text = if f.need_files > 0 || f.need_bytes > 0 {
                format!(
                    "{:.0}% · faltam {} arquivos ({})",
                    f.progress,
                    f.need_files,
                    format_bytes(f.need_bytes)
                )
            } else if f.state_tone == 1 {
                format!("{:.0}%", f.progress)
            } else {
                String::new()
            };

            let can_revert = f.folder_type_raw == "receiveonly" && f.receive_only_total_items > 0;
            let can_override = f.folder_type_raw == "sendonly" && (f.need_files > 0 || f.need_bytes > 0);

            FolderItem {
                id: SharedString::from(f.id),
                label: SharedString::from(f.label),
                path: SharedString::from(f.path),
                folder_type: SharedString::from(f.folder_type),
                paused: f.paused,
                can_revert,
                can_override,
                state_label: SharedString::from(f.state_label),
                state_tone: f.state_tone,
                progress: f.progress,
                stats_text: SharedString::from(stats_text),
                need_text: SharedString::from(need_text),
                error_message: SharedString::from(f.error_message),
            }
        })
        .collect();

    let device_items: Vec<DeviceItem> = snapshot
        .devices
        .into_iter()
        .map(|d| {
            let (status_label, status_tone) = if d.paused {
                ("Pausado".to_string(), 2)
            } else if d.connected {
                if let Some(pct) = d.completion_percent {
                    if pct < 99.9 {
                        (format!("Sincronizando · {:.0}%", pct), 1)
                    } else {
                        ("Conectado".to_string(), 0)
                    }
                } else {
                    ("Conectado".to_string(), 0)
                }
            } else {
                ("Desconectado".to_string(), 2)
            };

            let detail_text = if d.connected {
                let mut parts = Vec::new();
                if !d.address.is_empty() {
                    parts.push(d.address);
                }
                if !d.conn_type.is_empty() {
                    parts.push(d.conn_type);
                }
                if !d.client_version.is_empty() {
                    parts.push(d.client_version);
                }
                if parts.is_empty() {
                    "Conectado".to_string()
                } else {
                    parts.join(" · ")
                }
            } else if d.paused {
                format!("Pausado · Visto por último: {}", d.last_seen)
            } else {
                format!("Offline · Visto por último: {}", d.last_seen)
            };

            let traffic_text = format!(
                "↓ {}  ·  ↑ {}",
                format_bytes(d.in_bytes_total),
                format_bytes(d.out_bytes_total)
            );

            DeviceItem {
                short_id: SharedString::from(short_device_id(&d.id)),
                id: SharedString::from(d.id),
                name: SharedString::from(d.name),
                paused: d.paused,
                connected: d.connected,
                status_label: SharedString::from(status_label),
                status_tone,
                detail_text: SharedString::from(detail_text),
                traffic_text: SharedString::from(traffic_text),
            }
        })
        .collect();

    let pending_device_items: Vec<PendingDeviceItem> = snapshot
        .pending_devices
        .into_iter()
        .map(|pd| PendingDeviceItem {
            short_id: SharedString::from(short_device_id(&pd.id)),
            id: SharedString::from(pd.id),
            name: SharedString::from(pd.name),
            address: SharedString::from(pd.address),
        })
        .collect();

    let pending_folder_items: Vec<PendingFolderItem> = snapshot
        .pending_folders
        .into_iter()
        .map(|pf| PendingFolderItem {
            folder_id: SharedString::from(pf.folder_id),
            label: SharedString::from(pf.label),
            offered_by_id: SharedString::from(pf.offered_by_id),
            offered_by_name: SharedString::from(pf.offered_by_name),
            already_exists: pf.already_exists_locally,
        })
        .collect();

    let was_disconnected = cache.connected != Some(true);
    let recovered_from_offline = cache.connected == Some(false);
    let version_changed = cache.version != version;
    let local_id_changed = cache.local_id != local_id;
    let full_id_changed = cache.full_id != full_id;
    let uptime_changed = cache.uptime != uptime;
    let down_changed = cache.down_rate != down_rate;
    let up_changed = cache.up_rate != up_rate;
    let traffic_changed = cache.total_traffic != total_traffic;
    let bw_changed = cache.bandwidth_summary != bw_summary;
    let connected_devs_changed = cache.connected_devices != connected_devices;
    let all_paused_changed = cache.all_devices_paused != all_devices_paused;
    let folders_changed = cache.folders != folder_items;
    let devices_changed = cache.devices != device_items;
    let pending_devs_changed = cache.pending_devices != pending_device_items;
    let pending_folders_changed = cache.pending_folders != pending_folder_items;
    let has_sys_error = !sys_error.is_empty();

    let any_changed = was_disconnected
        || version_changed
        || local_id_changed
        || full_id_changed
        || uptime_changed
        || down_changed
        || up_changed
        || traffic_changed
        || bw_changed
        || sync_bw_inputs
        || connected_devs_changed
        || all_paused_changed
        || folders_changed
        || devices_changed
        || pending_devs_changed
        || pending_folders_changed
        || has_sys_error;

    if !any_changed {
        return;
    }

    cache.connected = Some(true);
    if version_changed {
        cache.version = version.clone();
    }
    if local_id_changed {
        cache.local_id = local_id.clone();
    }
    if full_id_changed {
        cache.full_id = full_id.clone();
    }
    if uptime_changed {
        cache.uptime = uptime.clone();
    }
    if down_changed {
        cache.down_rate = down_rate.clone();
    }
    if up_changed {
        cache.up_rate = up_rate.clone();
    }
    if traffic_changed {
        cache.total_traffic = total_traffic.clone();
    }
    if bw_changed {
        cache.bandwidth_summary = bw_summary.clone();
    }
    cache.connected_devices = connected_devices;
    cache.all_devices_paused = all_devices_paused;
    if folders_changed {
        cache.folders = folder_items.clone();
    }
    if devices_changed {
        cache.devices = device_items.clone();
    }
    if pending_devs_changed {
        cache.pending_devices = pending_device_items.clone();
    }
    if pending_folders_changed {
        cache.pending_folders = pending_folder_items.clone();
    }

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        if was_disconnected {
            ui.set_connected(true);
        }
        if version_changed {
            ui.set_version_text(version.into());
        }
        if local_id_changed {
            ui.set_local_id_text(local_id.into());
        }
        if full_id_changed {
            ui.set_full_local_id_text(full_id.into());
        }
        if ui.get_wizard_device_name().is_empty() && !my_device_name.is_empty() {
            ui.set_wizard_device_name(my_device_name.into());
        }
        if uptime_changed {
            ui.set_uptime_text(uptime.into());
        }
        if down_changed {
            ui.set_down_rate_text(down_rate.into());
        }
        if up_changed {
            ui.set_up_rate_text(up_rate.into());
        }
        if traffic_changed {
            ui.set_total_traffic_text(total_traffic.into());
        }
        if has_sys_error || was_disconnected {
            ui.set_banner_error(sys_error.into());
        }
        if recovered_from_offline {
            ui.set_notice_text("".into());
        }
        if connected_devs_changed {
            ui.set_connected_devices_count(connected_devices);
        }
        if all_paused_changed {
            ui.set_all_devices_paused(all_devices_paused);
        }
        if bw_changed {
            ui.set_bandwidth_summary_text(bw_summary.into());
        }
        if sync_bw_inputs {
            ui.set_settings_max_recv_kbps(max_recv.to_string().into());
            ui.set_settings_max_send_kbps(max_send.to_string().into());
            ui.set_opt_limit_lan(syncthing_opts.limit_bandwidth_in_lan);
            ui.set_opt_global_discovery(syncthing_opts.global_announce_enabled);
            ui.set_opt_local_discovery(syncthing_opts.local_announce_enabled);
            ui.set_opt_relays(syncthing_opts.relays_enabled);
            ui.set_opt_nat(syncthing_opts.nat_enabled);
        }
        if folders_changed {
            ui.set_folders(ModelRc::from(Rc::new(VecModel::from(folder_items))));
        }
        if devices_changed {
            ui.set_devices(ModelRc::from(Rc::new(VecModel::from(device_items))));
        }
        if pending_devs_changed {
            ui.set_pending_devices(ModelRc::from(Rc::new(VecModel::from(pending_device_items))));
        }
        if pending_folders_changed {
            ui.set_pending_folders(ModelRc::from(Rc::new(VecModel::from(pending_folder_items))));
        }
    });
}

fn sync_settings_to_ui(ui_weak: &Weak<AppWindow>, settings: &AppSettings) {
    let url = settings.base_url.clone();
    let api_key = settings.api_key.clone();
    let poll = settings.poll_interval_secs.to_string();
    let ignore_tls = settings.ignore_tls_errors;
    let close_behavior_idx = settings.close_behavior.to_index();
    let notifications = settings.notifications_enabled;
    let check_updates = settings.check_updates_enabled;
    let include_prereleases = settings.include_prereleases;

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_settings_url(url.into());
        ui.set_settings_api_key(api_key.into());
        ui.set_settings_poll_secs(poll.into());
        ui.set_settings_ignore_tls(ignore_tls);
        ui.set_settings_close_behavior(close_behavior_idx);
        ui.set_settings_notifications(notifications);
        ui.set_settings_check_updates(check_updates);
        ui.set_settings_include_prereleases(include_prereleases);
    });
}

fn spawn_update_check(
    ui_weak: &Weak<AppWindow>,
    state: &WorkerState,
    manual: bool,
    initial_delay: Duration,
) {
    if state
        .update_busy
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let ui_weak = ui_weak.clone();
    let include_prereleases = state.settings.include_prereleases;
    let notifications_enabled = state.settings.notifications_enabled;
    let pending_update = Arc::clone(&state.pending_update);
    let update_busy = Arc::clone(&state.update_busy);
    let last_notified = Arc::clone(&state.last_notified_update_tag);

    if manual {
        let _ = ui_weak.upgrade_in_event_loop(|ui| {
            ui.set_update_checking(true);
            ui.set_update_status_text("Verificando atualizações no GitHub...".into());
        });
    }

    thread::spawn(move || {
        if !initial_delay.is_zero() {
            thread::sleep(initial_delay);
        }

        let res = updater::check_for_update(include_prereleases);
        let (can_self_update, _) = updater::current_exe_info();

        match res {
            Ok(UpdateCheckResult::Available(info)) => {
                let tag = info.tag.clone();
                let label = if info.prerelease {
                    format!("Nova versão {tag} (pré-release) disponível!")
                } else {
                    format!("Nova versão {tag} disponível!")
                };

                if let Ok(mut slot) = pending_update.lock() {
                    *slot = Some(info);
                }

                if notifications_enabled {
                    let should_notify = last_notified
                        .lock()
                        .ok()
                        .map(|mut g| {
                            if g.as_deref() == Some(tag.as_str()) {
                                false
                            } else {
                                *g = Some(tag.clone());
                                true
                            }
                        })
                        .unwrap_or(false);
                    if should_notify {
                        notify::send_notification(
                            "Atualização do Syncthing GUI",
                            &format!("Versão {tag} disponível para instalação."),
                            false,
                        );
                    }
                }

                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_update_checking(false);
                    ui.set_update_available(true);
                    ui.set_update_banner_dismissed(false);
                    ui.set_update_version(tag.into());
                    ui.set_update_can_self_update(can_self_update);
                    ui.set_update_status_text(label.into());
                });
            }
            Ok(UpdateCheckResult::UpToDate { current_version }) => {
                if let Ok(mut slot) = pending_update.lock() {
                    *slot = None;
                }
                let msg = format!("Você já está na versão mais recente (v{current_version}).");
                let msg_for_notice = msg.clone();
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_update_checking(false);
                    ui.set_update_available(false);
                    ui.set_update_status_text(msg.into());
                });
                if manual {
                    push_notice(&ui_weak, msg_for_notice);
                }
            }
            Err(err) => {
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_update_checking(false);
                    if manual {
                        ui.set_update_status_text(err.into());
                    }
                });
            }
        }

        update_busy.store(false, Ordering::SeqCst);
    });
}

fn spawn_update_apply(ui_weak: &Weak<AppWindow>, state: &WorkerState) {
    let info = state.pending_update.lock().ok().and_then(|g| g.clone());
    let Some(info) = info else {
        push_error(
            ui_weak,
            "Nenhuma atualização pendente. Clique em Verificar atualizações primeiro.".to_string(),
        );
        return;
    };

    let (can_self_update, _) = updater::current_exe_info();
    if !can_self_update {
        let url = info.release_url.clone();
        thread::spawn(move || {
            let _ = open::that_detached(&url);
        });
        push_notice(
            ui_weak,
            "Instalação gerenciada pelo sistema: página da release aberta no navegador.".to_string(),
        );
        return;
    }

    if state
        .update_busy
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let ui_weak = ui_weak.clone();
    let update_busy = Arc::clone(&state.update_busy);
    let restart_exe_on_exit = Arc::clone(&state.restart_exe_on_exit);
    let tag = info.tag.clone();
    let tag_downloading = tag.clone();

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_update_applying(true);
        ui.set_update_status_text(
            format!("Baixando {tag_downloading} e verificando SHA-256...").into(),
        );
    });

    thread::spawn(move || {
        match updater::download_and_apply_update(&info) {
            Ok(exe_path) => {
                if let Ok(mut slot) = restart_exe_on_exit.lock() {
                    *slot = Some(exe_path);
                }
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_update_status_text(
                        format!("Atualizado para {tag}! Reiniciando...").into(),
                    );
                    let _ = slint::quit_event_loop();
                });
            }
            Err(err) => {
                let err_for_status = err.clone();
                let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                    ui.set_update_applying(false);
                    ui.set_update_status_text(err_for_status.into());
                });
                push_error(&ui_weak, err);
            }
        }
        update_busy.store(false, Ordering::SeqCst);
    });
}

fn push_notice(ui_weak: &Weak<AppWindow>, msg: String) {
    let ui_weak_for_timer = ui_weak.clone();
    let expected = msg.clone();
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_notice_text(msg.into());
        slint::Timer::single_shot(Duration::from_secs(5), move || {
            if let Some(ui) = ui_weak_for_timer.upgrade() {
                if ui.get_notice_text().as_str() == expected {
                    ui.set_notice_text("".into());
                }
            }
        });
    });
}

fn push_error(ui_weak: &Weak<AppWindow>, msg: String) {
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_banner_error(msg.into());
    });
}
