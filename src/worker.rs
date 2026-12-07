use crate::config::{
    discover_syncthing_config, normalize_base_url, save_settings, AppSettings, CloseBehavior,
};
use crate::format::{format_bytes, format_rate, format_uptime, short_device_id};
use crate::service::{self, ServiceStatus};
use crate::syncthing::{RateSample, SyncthingClient, SyncthingSnapshot};
use crate::{AppWindow, DeviceItem, FolderItem};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug)]
pub enum WorkerCommand {
    RefreshNow,
    RescanFolder(String),
    RescanAll,
    ToggleFolderPause { id: String, paused: bool },
    ToggleDevicePause { id: String, paused: bool },
    UpdateSettings(AppSettings),
    AutoDetectConfig,
    StartService,
    StopService,
    RestartService,
    SetAutostart(bool),
    SaveCloseBehavior(CloseBehavior),
    StopSyncthingAndExit,
    Shutdown,
}

pub fn spawn_worker(
    ui_weak: Weak<AppWindow>,
    initial_settings: AppSettings,
    initial_notice: Option<String>,
    allow_close: Arc<AtomicBool>,
) -> (Sender<WorkerCommand>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<WorkerCommand>();

    let handle = thread::spawn(move || {
        worker_loop(ui_weak, rx, initial_settings, initial_notice, allow_close);
    });

    (tx, handle)
}

fn worker_loop(
    ui_weak: Weak<AppWindow>,
    rx: Receiver<WorkerCommand>,
    mut settings: AppSettings,
    initial_notice: Option<String>,
    allow_close: Arc<AtomicBool>,
) {
    let mut client = SyncthingClient::new(&settings);
    let mut prev_sample: Option<RateSample> = None;

    if let Some(notice) = initial_notice {
        push_notice(&ui_weak, notice);
    }

    // Initial fetch immediately on startup
    poll_once(&ui_weak, &client, &mut prev_sample);

    loop {
        let wait = Duration::from_secs(settings.poll_interval_secs.clamp(1, 60));
        match rx.recv_timeout(wait) {
            Ok(cmd) => match cmd {
                WorkerCommand::Shutdown => break,
                WorkerCommand::RefreshNow => {
                    poll_once(&ui_weak, &client, &mut prev_sample);
                }
                WorkerCommand::RescanFolder(id) => match client.rescan_folder(&id) {
                    Ok(()) => {
                        push_notice(&ui_weak, "Escaneamento iniciado.".to_string());
                        poll_once(&ui_weak, &client, &mut prev_sample);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::RescanAll => match client.rescan_all() {
                    Ok(()) => {
                        push_notice(
                            &ui_weak,
                            "Escaneamento de todas as pastas iniciado.".to_string(),
                        );
                        poll_once(&ui_weak, &client, &mut prev_sample);
                    }
                    Err(err) => push_error(&ui_weak, err),
                },
                WorkerCommand::ToggleFolderPause { id, paused } => {
                    match client.set_folder_paused(&id, paused) {
                        Ok(()) => {
                            let msg = if paused {
                                "Pasta pausada."
                            } else {
                                "Pasta retomada."
                            };
                            push_notice(&ui_weak, msg.to_string());
                            poll_once(&ui_weak, &client, &mut prev_sample);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::ToggleDevicePause { id, paused } => {
                    match client.set_device_paused(&id, paused) {
                        Ok(()) => {
                            let msg = if paused {
                                "Dispositivo pausado."
                            } else {
                                "Dispositivo retomado."
                            };
                            push_notice(&ui_weak, msg.to_string());
                            poll_once(&ui_weak, &client, &mut prev_sample);
                        }
                        Err(err) => push_error(&ui_weak, err),
                    }
                }
                WorkerCommand::UpdateSettings(mut new_settings) => {
                    new_settings.base_url = normalize_base_url(&new_settings.base_url);
                    new_settings.poll_interval_secs = new_settings.poll_interval_secs.clamp(1, 60);
                    settings = new_settings;
                    client = SyncthingClient::new(&settings);
                    prev_sample = None;

                    match save_settings(&settings) {
                        Ok(()) => push_notice(&ui_weak, "Configurações salvas.".to_string()),
                        Err(err) => push_error(&ui_weak, err),
                    }
                    sync_settings_to_ui(&ui_weak, &settings);
                    poll_once(&ui_weak, &client, &mut prev_sample);
                }
                WorkerCommand::AutoDetectConfig => {
                    if let Some(discovered) = discover_syncthing_config() {
                        settings.base_url = discovered.base_url;
                        settings.api_key = discovered.api_key;
                        client = SyncthingClient::new(&settings);
                        prev_sample = None;

                        let _ = save_settings(&settings);
                        sync_settings_to_ui(&ui_weak, &settings);
                        push_notice(
                            &ui_weak,
                            format!("Detectado em {}", discovered.source_path.display()),
                        );
                        poll_once(&ui_weak, &client, &mut prev_sample);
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
                    match service::start_service() {
                        Ok(()) => {
                            push_notice(
                                &ui_weak,
                                "Serviço syncthing iniciado via systemd. Conectando...".to_string(),
                            );
                            push_service_status(&ui_weak, service::query_status());
                            thread::sleep(Duration::from_millis(800));
                            poll_once(&ui_weak, &client, &mut prev_sample);
                        }
                        Err(err) => {
                            push_error(&ui_weak, err);
                            push_service_status(&ui_weak, service::query_status());
                        }
                    }
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::StopService => {
                    set_service_busy(&ui_weak, true);
                    match service::stop_service() {
                        Ok(()) => {
                            prev_sample = None;
                            push_notice(
                                &ui_weak,
                                "Serviço syncthing parado via systemd.".to_string(),
                            );
                            poll_once(&ui_weak, &client, &mut prev_sample);
                        }
                        Err(err) => {
                            push_error(&ui_weak, err);
                            push_service_status(&ui_weak, service::query_status());
                        }
                    }
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::RestartService => {
                    set_service_busy(&ui_weak, true);
                    match service::restart_service() {
                        Ok(()) => {
                            prev_sample = None;
                            push_notice(
                                &ui_weak,
                                "Serviço syncthing reiniciado via systemd.".to_string(),
                            );
                            push_service_status(&ui_weak, service::query_status());
                            thread::sleep(Duration::from_millis(800));
                            poll_once(&ui_weak, &client, &mut prev_sample);
                        }
                        Err(err) => {
                            push_error(&ui_weak, err);
                            push_service_status(&ui_weak, service::query_status());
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
                    push_service_status(&ui_weak, service::query_status());
                    set_service_busy(&ui_weak, false);
                }
                WorkerCommand::SaveCloseBehavior(behavior) => {
                    settings.close_behavior = behavior;
                    let _ = save_settings(&settings);
                    sync_settings_to_ui(&ui_weak, &settings);
                }
                WorkerCommand::StopSyncthingAndExit => {
                    let svc = service::query_status();
                    if svc.available && svc.active {
                        let _ = service::stop_service();
                    } else {
                        let _ = client.shutdown();
                    }

                    allow_close.store(true, Ordering::SeqCst);
                    let _ = ui_weak.upgrade_in_event_loop(|ui| {
                        let _ = ui.hide();
                    });
                    break;
                }
            },
            Err(RecvTimeoutError::Timeout) => {
                poll_once(&ui_weak, &client, &mut prev_sample);
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn poll_once(
    ui_weak: &Weak<AppWindow>,
    client: &SyncthingClient,
    prev_sample: &mut Option<RateSample>,
) {
    let svc_status = service::query_status();
    push_service_status(ui_weak, svc_status);

    match client.fetch_snapshot(prev_sample.as_ref()) {
        Ok((snapshot, sample)) => {
            *prev_sample = Some(sample);
            apply_snapshot(ui_weak, snapshot);
        }
        Err(err) => {
            *prev_sample = None;
            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                ui.set_connected(false);
                ui.set_down_rate_text("0 B/s".into());
                ui.set_up_rate_text("0 B/s".into());
                ui.set_banner_error(err.into());
            });
        }
    }
}

fn push_service_status(ui_weak: &Weak<AppWindow>, status: ServiceStatus) {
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

fn apply_snapshot(ui_weak: &Weak<AppWindow>, snapshot: SyncthingSnapshot) {
    let connected_devices = snapshot.devices.iter().filter(|d| d.connected).count() as i32;
    let version = snapshot.version;
    let local_id = short_device_id(&snapshot.my_id);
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
            let stats_text = if f.paused {
                "Sincronização pausada".to_string()
            } else {
                format!(
                    "{} arquivos · {}",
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

            FolderItem {
                id: SharedString::from(f.id),
                label: SharedString::from(f.label),
                path: SharedString::from(f.path),
                folder_type: SharedString::from(f.folder_type),
                paused: f.paused,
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
                ("Pausado", 2)
            } else if d.connected {
                ("Conectado", 0)
            } else {
                ("Desconectado", 2)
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
                "Sincronização pausada para este dispositivo".to_string()
            } else {
                "Sem conexão ativa".to_string()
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

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_connected(true);
        ui.set_version_text(version.into());
        ui.set_local_id_text(local_id.into());
        ui.set_uptime_text(uptime.into());
        ui.set_down_rate_text(down_rate.into());
        ui.set_up_rate_text(up_rate.into());
        ui.set_total_traffic_text(total_traffic.into());
        ui.set_banner_error(sys_error.into());
        ui.set_connected_devices_count(connected_devices);
        ui.set_folders(ModelRc::from(Rc::new(VecModel::from(folder_items))));
        ui.set_devices(ModelRc::from(Rc::new(VecModel::from(device_items))));
    });
}

fn sync_settings_to_ui(ui_weak: &Weak<AppWindow>, settings: &AppSettings) {
    let url = settings.base_url.clone();
    let api_key = settings.api_key.clone();
    let poll = settings.poll_interval_secs.to_string();
    let ignore_tls = settings.ignore_tls_errors;
    let close_behavior_idx = settings.close_behavior.to_index();

    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_settings_url(url.into());
        ui.set_settings_api_key(api_key.into());
        ui.set_settings_poll_secs(poll.into());
        ui.set_settings_ignore_tls(ignore_tls);
        ui.set_settings_close_behavior(close_behavior_idx);
    });
}

fn push_notice(ui_weak: &Weak<AppWindow>, msg: String) {
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_notice_text(msg.into());
    });
}

fn push_error(ui_weak: &Weak<AppWindow>, msg: String) {
    let _ = ui_weak.upgrade_in_event_loop(move |ui| {
        ui.set_banner_error(msg.into());
    });
}
