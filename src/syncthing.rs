use crate::config::{expand_tilde, AppSettings};
use crate::format::{
    compute_progress_percent, format_iso_timestamp, translate_folder_state, translate_folder_type,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use ureq::tls::{TlsConfig, TlsProvider};
use ureq::Agent;

#[derive(Debug, Clone)]
pub struct RateSample {
    pub timestamp: Instant,
    pub in_bytes: u64,
    pub out_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct FolderSnapshot {
    pub id: String,
    pub label: String,
    pub path: String,
    pub folder_type: String,
    pub folder_type_raw: String,
    pub paused: bool,
    pub state_label: String,
    pub state_tone: i32,
    pub progress: f32,
    pub global_files: u64,
    pub global_bytes: u64,
    pub need_files: u64,
    pub need_bytes: u64,
    pub receive_only_total_items: u64,
    pub fs_watcher_enabled: bool,
    pub rescan_interval_s: u64,
    pub versioning_type: String,
    pub versioning_param: String,
    pub error_message: String,
    pub shared_device_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FolderUpdate {
    pub id: String,
    pub label: String,
    pub folder_type: String,
    pub shared_device_ids: Vec<String>,
    pub fs_watcher_enabled: bool,
    pub rescan_interval_s: u64,
    pub versioning_type_idx: i32,
    pub versioning_param: String,
}

#[derive(Debug, Clone)]
pub struct DeviceUpdate {
    pub id: String,
    pub name: String,
    pub addresses: Vec<String>,
    pub compression: String,
    pub auto_accept_folders: bool,
    pub introducer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncthingOptions {
    pub max_recv_kbps: i64,
    pub max_send_kbps: i64,
    pub limit_bandwidth_in_lan: bool,
    pub global_announce_enabled: bool,
    pub local_announce_enabled: bool,
    pub relays_enabled: bool,
    pub nat_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct RecentChangeEntry {
    pub time: String,
    pub folder_label: String,
    pub action: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct SystemLogEntry {
    pub when: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct PendingDevice {
    pub id: String,
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub struct PendingFolder {
    pub folder_id: String,
    pub label: String,
    pub offered_by_id: String,
    pub offered_by_name: String,
    pub already_exists_locally: bool,
}

#[derive(Debug, Clone)]
pub struct NeededFileEntry {
    pub name: String,
    pub size: u64,
    pub stage: String,
}

#[derive(Debug, Clone)]
pub struct FolderFileError {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct ConflictFile {
    pub relative_path: String,
    pub full_path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct FolderDetails {
    pub folder_id: String,
    pub label: String,
    pub path: String,
    pub last_file_summary: String,
    pub needed_files: Vec<NeededFileEntry>,
    pub file_errors: Vec<FolderFileError>,
    pub conflicts: Vec<ConflictFile>,
}

#[derive(Debug, Clone)]
pub struct DeviceSnapshot {
    pub id: String,
    pub name: String,
    pub paused: bool,
    pub connected: bool,
    pub address: String,
    pub conn_type: String,
    pub client_version: String,
    pub in_bytes_total: u64,
    pub out_bytes_total: u64,
    pub addresses: Vec<String>,
    pub compression: String,
    pub auto_accept_folders: bool,
    pub introducer: bool,
    pub last_seen: String,
    pub completion_percent: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct SyncthingSnapshot {
    pub my_id: String,
    pub my_device_name: String,
    pub version: String,
    pub uptime_secs: u64,
    pub down_rate_bps: f64,
    pub up_rate_bps: f64,
    pub total_in_bytes: u64,
    pub total_out_bytes: u64,
    pub options: SyncthingOptions,
    pub folders: Vec<FolderSnapshot>,
    pub devices: Vec<DeviceSnapshot>,
    pub pending_devices: Vec<PendingDevice>,
    pub pending_folders: Vec<PendingFolder>,
    pub system_errors: Vec<String>,
}

pub struct SyncthingClient {
    agent: Agent,
    base_url: String,
    api_key: String,
}

impl SyncthingClient {
    pub fn new(settings: &AppSettings) -> Self {
        let tls_config = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .disable_verification(settings.ignore_tls_errors)
            .build();

        let agent: Agent = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(2)))
            .timeout_global(Some(Duration::from_secs(5)))
            .tls_config(tls_config)
            .build()
            .into();

        Self {
            agent,
            base_url: settings.base_url.trim_end_matches('/').to_string(),
            api_key: settings.api_key.trim().to_string(),
        }
    }

    fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .agent
            .get(&url)
            .header("X-API-Key", &self.api_key)
            .call()
            .map_err(|e| format_ureq_error(e, &self.base_url))?;

        resp.into_body()
            .read_json::<T>()
            .map_err(|e| format!("Resposta inválida da API ({path}): {e}"))
    }

    fn post_empty(&self, path: &str) -> Result<(), String> {
        let url = format!("{}{}", self.base_url, path);
        self.agent
            .post(&url)
            .header("X-API-Key", &self.api_key)
            .send_empty()
            .map_err(|e| format_ureq_error(e, &self.base_url))?;
        Ok(())
    }

    fn post_json<B: Serialize>(&self, path: &str, body: &B) -> Result<(), String> {
        let url = format!("{}{}", self.base_url, path);
        self.agent
            .post(&url)
            .header("X-API-Key", &self.api_key)
            .send_json(body)
            .map_err(|e| format_ureq_error(e, &self.base_url))?;
        Ok(())
    }

    fn patch_json<B: Serialize>(&self, path: &str, body: &B) -> Result<(), String> {
        let url = format!("{}{}", self.base_url, path);
        self.agent
            .patch(&url)
            .header("X-API-Key", &self.api_key)
            .send_json(body)
            .map_err(|e| format_ureq_error(e, &self.base_url))?;
        Ok(())
    }

    fn delete(&self, path: &str) -> Result<(), String> {
        let url = format!("{}{}", self.base_url, path);
        self.agent
            .delete(&url)
            .header("X-API-Key", &self.api_key)
            .call()
            .map_err(|e| format_ureq_error(e, &self.base_url))?;
        Ok(())
    }

    pub fn fetch_snapshot(
        &self,
        prev_sample: Option<&RateSample>,
        cached_version: Option<&str>,
    ) -> Result<(SyncthingSnapshot, RateSample), String> {
        let status: ApiSystemStatus = self.get_json("/rest/system/status")?;
        let version = match cached_version {
            Some(v) if !v.is_empty() => v.to_string(),
            _ => self
                .get_json::<ApiSystemVersion>("/rest/system/version")
                .unwrap_or_default()
                .version,
        };
        let config_folders: Vec<ApiConfigFolder> = self.get_json("/rest/config/folders")?;
        let config_devices: Vec<ApiConfigDevice> = self.get_json("/rest/config/devices")?;
        let connections: ApiConnectionsResponse = self.get_json("/rest/system/connections")?;
        let options: ApiConfigOptions = self.get_json("/rest/config/options").unwrap_or_default();
        let device_stats: HashMap<String, ApiDeviceStats> =
            self.get_json("/rest/stats/device").unwrap_or_default();
        let errors_resp: ApiSystemErrors = self.get_json("/rest/system/error").unwrap_or_default();
        let pending_devs_map: HashMap<String, ApiPendingDevice> = self
            .get_json("/rest/cluster/pending/devices")
            .unwrap_or_default();
        let pending_folders_map: HashMap<String, ApiPendingFolderEntry> = self
            .get_json("/rest/cluster/pending/folders")
            .unwrap_or_default();

        let now = Instant::now();
        let (down_rate_bps, up_rate_bps) = if let Some(prev) = prev_sample {
            let dt = now.duration_since(prev.timestamp).as_secs_f64();
            if dt > 0.05 {
                let d_in = connections.total.in_bytes_total.saturating_sub(prev.in_bytes) as f64;
                let d_out = connections
                    .total
                    .out_bytes_total
                    .saturating_sub(prev.out_bytes) as f64;
                (d_in / dt, d_out / dt)
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };

        let sample = RateSample {
            timestamp: now,
            in_bytes: connections.total.in_bytes_total,
            out_bytes: connections.total.out_bytes_total,
        };

        let mut folders = Vec::with_capacity(config_folders.len());
        for f in config_folders {
            let db_status = if f.paused {
                ApiFolderStatus::default()
            } else {
                let query = format!("/rest/db/status?folder={}", url_encode(&f.id));
                self.get_json::<ApiFolderStatus>(&query).unwrap_or_default()
            };

            let has_error = !db_status.error.is_empty() || db_status.errors > 0 || db_status.pull_errors > 0;
            let (state_label, state_tone) =
                translate_folder_state(&db_status.state, f.paused, has_error);
            let progress = if f.paused {
                100.0
            } else {
                compute_progress_percent(
                    db_status.global_bytes,
                    db_status.in_sync_bytes,
                    db_status.need_files,
                )
            };

            let error_message = if !db_status.error.is_empty() {
                db_status.error
            } else if db_status.pull_errors > 0 {
                format!("{} erro(s) ao sincronizar", db_status.pull_errors)
            } else if db_status.errors > 0 {
                format!("{} erro(s) na pasta", db_status.errors)
            } else {
                String::new()
            };

            let label = if f.label.trim().is_empty() {
                f.id.clone()
            } else {
                f.label
            };

            let shared_device_ids: Vec<String> = f
                .devices
                .into_iter()
                .map(|d| d.device_id)
                .filter(|id| !id.is_empty() && id != &status.my_id)
                .collect();

            let (versioning_type, versioning_param) = extract_versioning_info(&f.versioning);

            folders.push(FolderSnapshot {
                id: f.id,
                label,
                path: f.path,
                folder_type: translate_folder_type(&f.folder_type).to_string(),
                folder_type_raw: f.folder_type,
                paused: f.paused,
                state_label: state_label.to_string(),
                state_tone,
                progress,
                global_files: db_status.global_files,
                global_bytes: db_status.global_bytes,
                need_files: db_status.need_files,
                need_bytes: db_status.need_bytes,
                receive_only_total_items: db_status.receive_only_total_items,
                fs_watcher_enabled: f.fs_watcher_enabled,
                rescan_interval_s: f.rescan_interval_s,
                versioning_type,
                versioning_param,
                error_message,
                shared_device_ids,
            });
        }
        folders.sort_by_key(|a| a.label.to_lowercase());

        let mut devices = Vec::new();
        let mut my_device_name = String::new();
        for d in config_devices {
            if d.device_id == status.my_id {
                my_device_name = d.name;
                continue;
            }
            let conn = connections.connections.get(&d.device_id);
            let name = if d.name.trim().is_empty() {
                crate::format::short_device_id(&d.device_id)
            } else {
                d.name
            };
            let connected = conn.map(|c| c.connected).unwrap_or(false);
            let completion_percent = if connected && !d.paused {
                self.get_json::<ApiCompletionResponse>(&format!(
                    "/rest/db/completion?device={}",
                    url_encode(&d.device_id)
                ))
                .ok()
                .map(|c| c.completion as f32)
            } else {
                None
            };
            let last_seen = device_stats
                .get(&d.device_id)
                .map(|s| format_iso_timestamp(&s.last_seen))
                .unwrap_or_else(|| "Nunca".to_string());

            devices.push(DeviceSnapshot {
                id: d.device_id,
                name,
                paused: d.paused,
                connected,
                address: conn.map(|c| c.address.clone()).unwrap_or_default(),
                conn_type: conn.map(|c| c.conn_type.clone()).unwrap_or_default(),
                client_version: conn.map(|c| c.client_version.clone()).unwrap_or_default(),
                in_bytes_total: conn.map(|c| c.in_bytes_total).unwrap_or(0),
                out_bytes_total: conn.map(|c| c.out_bytes_total).unwrap_or(0),
                addresses: if d.addresses.is_empty() {
                    vec!["dynamic".to_string()]
                } else {
                    d.addresses
                },
                compression: if d.compression.is_empty() {
                    "metadata".to_string()
                } else {
                    d.compression
                },
                auto_accept_folders: d.auto_accept_folders,
                introducer: d.introducer,
                last_seen,
                completion_percent,
            });
        }
        devices.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let mut device_names_by_id: HashMap<String, String> = HashMap::new();
        for d in &devices {
            device_names_by_id.insert(d.id.clone(), d.name.clone());
        }

        let mut pending_devices: Vec<PendingDevice> = pending_devs_map
            .into_iter()
            .map(|(id, info)| {
                let name = if info.name.trim().is_empty() {
                    crate::format::short_device_id(&id)
                } else {
                    info.name
                };
                PendingDevice {
                    id,
                    name,
                    address: info.address,
                }
            })
            .collect();
        pending_devices.sort_by_key(|d| d.name.to_lowercase());

        let mut pending_folders: Vec<PendingFolder> = Vec::new();
        for (folder_id, entry) in pending_folders_map {
            let already_exists_locally = folders.iter().any(|f| f.id == folder_id);
            for (offered_by_id, offer) in entry.offered_by {
                let offered_by_name = device_names_by_id
                    .get(&offered_by_id)
                    .cloned()
                    .unwrap_or_else(|| crate::format::short_device_id(&offered_by_id));
                let label = if offer.label.trim().is_empty() {
                    folder_id.clone()
                } else {
                    offer.label
                };
                pending_folders.push(PendingFolder {
                    folder_id: folder_id.clone(),
                    label,
                    offered_by_id,
                    offered_by_name,
                    already_exists_locally,
                });
            }
        }
        pending_folders.sort_by_key(|f| f.label.to_lowercase());

        let system_errors = errors_resp
            .errors
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.message)
            .collect();

        Ok((
            SyncthingSnapshot {
                my_id: status.my_id,
                my_device_name,
                version,
                uptime_secs: status.uptime,
                down_rate_bps,
                up_rate_bps,
                total_in_bytes: connections.total.in_bytes_total,
                total_out_bytes: connections.total.out_bytes_total,
                options: SyncthingOptions {
                    max_recv_kbps: options.max_recv_kbps.max(0),
                    max_send_kbps: options.max_send_kbps.max(0),
                    limit_bandwidth_in_lan: options.limit_bandwidth_in_lan,
                    global_announce_enabled: options.global_announce_enabled,
                    local_announce_enabled: options.local_announce_enabled,
                    relays_enabled: options.relays_enabled,
                    nat_enabled: options.nat_enabled,
                },
                folders,
                devices,
                pending_devices,
                pending_folders,
                system_errors,
            },
            sample,
        ))
    }

    pub fn rescan_folder(&self, folder_id: &str) -> Result<(), String> {
        let path = format!("/rest/db/scan?folder={}", url_encode(folder_id));
        self.post_empty(&path)
    }

    pub fn rescan_all(&self) -> Result<(), String> {
        self.post_empty("/rest/db/scan")
    }

    pub fn set_folder_paused(&self, folder_id: &str, paused: bool) -> Result<(), String> {
        #[derive(Serialize)]
        struct PausePatch {
            paused: bool,
        }
        let path = format!("/rest/config/folders/{}", url_encode(folder_id));
        self.patch_json(&path, &PausePatch { paused })
    }

    pub fn set_device_paused(&self, device_id: &str, paused: bool) -> Result<(), String> {
        #[derive(Serialize)]
        struct PausePatch {
            paused: bool,
        }
        let path = format!("/rest/config/devices/{}", url_encode(device_id));
        self.patch_json(&path, &PausePatch { paused })
    }

    pub fn shutdown(&self) -> Result<(), String> {
        self.post_empty("/rest/system/shutdown")
    }

    pub fn rename_local_device(&self, new_name: &str) -> Result<(), String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Informe um nome válido para este dispositivo.".to_string());
        }
        let status: ApiSystemStatus = self.get_json("/rest/system/status")?;
        if status.my_id.is_empty() {
            return Err("Não foi possível identificar o ID deste dispositivo.".to_string());
        }
        #[derive(Serialize)]
        struct NamePatch<'a> {
            name: &'a str,
        }
        let path = format!("/rest/config/devices/{}", url_encode(&status.my_id));
        self.patch_json(&path, &NamePatch { name: trimmed })
    }

    pub fn add_folder(
        &self,
        label: &str,
        raw_path: &str,
        folder_type: &str,
        share_with_all_devices: bool,
    ) -> Result<String, String> {
        let label = label.trim();
        let raw_path = raw_path.trim();
        if label.is_empty() {
            return Err("Informe um rótulo para a pasta (ex.: Documentos).".to_string());
        }
        if raw_path.is_empty() {
            return Err("Informe o caminho local da pasta.".to_string());
        }

        let resolved_path = expand_tilde(raw_path);
        fs::create_dir_all(&resolved_path).map_err(|e| {
            format!(
                "Não foi possível criar a pasta {}: {e}",
                resolved_path.display()
            )
        })?;

        let status: ApiSystemStatus = self.get_json("/rest/system/status")?;
        let existing_folders: Vec<ApiConfigFolder> =
            self.get_json("/rest/config/folders").unwrap_or_default();

        let base_slug = slugify_folder_id(label);
        let mut folder_id = base_slug.clone();
        let mut suffix = 2u32;
        while existing_folders.iter().any(|f| f.id == folder_id) {
            folder_id = format!("{base_slug}-{suffix}");
            suffix += 1;
        }

        let mut device_entries = Vec::new();
        if !status.my_id.is_empty() {
            device_entries.push(json!({ "deviceID": status.my_id }));
        }
        if share_with_all_devices {
            if let Ok(devs) = self.get_json::<Vec<ApiConfigDevice>>("/rest/config/devices") {
                for d in devs {
                    if d.device_id != status.my_id && !d.device_id.is_empty() {
                        device_entries.push(json!({ "deviceID": d.device_id }));
                    }
                }
            }
        }

        let mut folder_obj: Value = self
            .get_json("/rest/config/defaults/folder")
            .unwrap_or_else(|_| json!({}));

        if let Some(map) = folder_obj.as_object_mut() {
            map.insert("id".to_string(), json!(folder_id));
            map.insert("label".to_string(), json!(label));
            map.insert(
                "path".to_string(),
                json!(resolved_path.to_string_lossy().to_string()),
            );
            map.insert("type".to_string(), json!(folder_type));
            map.insert("paused".to_string(), json!(false));
            map.insert("devices".to_string(), Value::Array(device_entries));
        }

        self.post_json("/rest/config/folders", &folder_obj)?;
        Ok(folder_id)
    }

    pub fn add_device(
        &self,
        raw_device_id: &str,
        name: &str,
        share_existing_folders: bool,
    ) -> Result<(), String> {
        let device_id = raw_device_id.trim().to_uppercase();
        if device_id.len() < 7 {
            return Err("Informe um ID de dispositivo do Syncthing válido.".to_string());
        }

        let status: ApiSystemStatus = self.get_json("/rest/system/status")?;
        if device_id == status.my_id {
            return Err("Esse ID pertence a este próprio dispositivo.".to_string());
        }

        let mut device_obj: Value = self
            .get_json("/rest/config/defaults/device")
            .unwrap_or_else(|_| json!({}));

        let trimmed_name = name.trim();
        if let Some(map) = device_obj.as_object_mut() {
            map.insert("deviceID".to_string(), json!(device_id));
            if !trimmed_name.is_empty() {
                map.insert("name".to_string(), json!(trimmed_name));
            }
            map.insert("paused".to_string(), json!(false));
        }

        self.post_json("/rest/config/devices", &device_obj)?;

        if share_existing_folders {
            if let Ok(folders) = self.get_json::<Vec<Value>>("/rest/config/folders") {
                for folder in folders {
                    let Some(folder_id) = folder.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let mut devs = folder
                        .get("devices")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let already_shared = devs.iter().any(|entry| {
                        entry
                            .get("deviceID")
                            .and_then(Value::as_str)
                            .map(|id| id == device_id)
                            .unwrap_or(false)
                    });
                    if !already_shared {
                        devs.push(json!({ "deviceID": device_id }));
                        let patch_path = format!("/rest/config/folders/{}", url_encode(folder_id));
                        let _ = self.patch_json(&patch_path, &json!({ "devices": devs }));
                    }
                }
            }
        }

        Ok(())
    }

    pub fn update_folder(&self, update: &FolderUpdate) -> Result<(), String> {
        let label = update.label.trim();
        if label.is_empty() {
            return Err("O rótulo da pasta não pode ficar vazio.".to_string());
        }

        let status: ApiSystemStatus = self.get_json("/rest/system/status")?;
        let mut device_entries = Vec::new();
        if !status.my_id.is_empty() {
            device_entries.push(json!({ "deviceID": status.my_id }));
        }
        for dev_id in &update.shared_device_ids {
            if !dev_id.is_empty() && dev_id != &status.my_id {
                device_entries.push(json!({ "deviceID": dev_id }));
            }
        }

        let versioning = build_versioning_json(update.versioning_type_idx, &update.versioning_param);
        let path = format!("/rest/config/folders/{}", url_encode(&update.id));
        self.patch_json(
            &path,
            &json!({
                "label": label,
                "type": update.folder_type,
                "devices": device_entries,
                "fsWatcherEnabled": update.fs_watcher_enabled,
                "rescanIntervalS": update.rescan_interval_s,
                "versioning": versioning,
            }),
        )
    }

    pub fn get_folder_ignores(&self, folder_id: &str) -> Result<String, String> {
        let path = format!("/rest/db/ignores?folder={}", url_encode(folder_id));
        let resp: ApiFolderIgnores = self.get_json(&path)?;
        Ok(resp.ignore.unwrap_or_default().join("\n"))
    }

    pub fn set_folder_ignores(&self, folder_id: &str, text: &str) -> Result<(), String> {
        let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
        let path = format!("/rest/db/ignores?folder={}", url_encode(folder_id));
        self.post_json(&path, &json!({ "ignore": lines }))
    }

    pub fn revert_folder(&self, folder_id: &str) -> Result<(), String> {
        let path = format!("/rest/db/revert?folder={}", url_encode(folder_id));
        self.post_empty(&path)
    }

    pub fn override_folder(&self, folder_id: &str) -> Result<(), String> {
        let path = format!("/rest/db/override?folder={}", url_encode(folder_id));
        self.post_empty(&path)
    }

    pub fn delete_folder(&self, folder_id: &str) -> Result<(), String> {
        let path = format!("/rest/config/folders/{}", url_encode(folder_id));
        self.delete(&path)
    }

    pub fn update_device(&self, update: &DeviceUpdate) -> Result<(), String> {
        let trimmed = update.name.trim();
        if trimmed.is_empty() {
            return Err("Informe um nome válido para o dispositivo.".to_string());
        }
        let addrs: Vec<String> = update
            .addresses
            .iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();
        let addrs = if addrs.is_empty() {
            vec!["dynamic".to_string()]
        } else {
            addrs
        };
        let path = format!("/rest/config/devices/{}", url_encode(&update.id));
        self.patch_json(
            &path,
            &json!({
                "name": trimmed,
                "addresses": addrs,
                "compression": update.compression,
                "autoAcceptFolders": update.auto_accept_folders,
                "introducer": update.introducer,
            }),
        )
    }

    pub fn delete_device(&self, device_id: &str) -> Result<(), String> {
        let path = format!("/rest/config/devices/{}", url_encode(device_id));
        self.delete(&path)
    }

    pub fn dismiss_pending_device(&self, device_id: &str) -> Result<(), String> {
        let path = format!(
            "/rest/cluster/pending/devices?device={}",
            url_encode(device_id)
        );
        self.delete(&path)
    }

    pub fn dismiss_pending_folder(&self, folder_id: &str, device_id: &str) -> Result<(), String> {
        let path = format!(
            "/rest/cluster/pending/folders?folder={}&device={}",
            url_encode(folder_id),
            url_encode(device_id)
        );
        self.delete(&path)
    }

    pub fn accept_pending_folder(
        &self,
        folder_id: &str,
        label: &str,
        raw_path: &str,
        folder_type: &str,
        offered_by_device_id: &str,
    ) -> Result<(), String> {
        let existing_folders: Vec<Value> = self
            .get_json("/rest/config/folders")
            .unwrap_or_default();

        if let Some(existing) = existing_folders
            .into_iter()
            .find(|f| f.get("id").and_then(Value::as_str) == Some(folder_id))
        {
            let mut devs = existing
                .get("devices")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let already_has = devs.iter().any(|entry| {
                entry
                    .get("deviceID")
                    .and_then(Value::as_str)
                    .map(|id| id == offered_by_device_id)
                    .unwrap_or(false)
            });
            if !already_has {
                devs.push(json!({ "deviceID": offered_by_device_id }));
                let patch_path = format!("/rest/config/folders/{}", url_encode(folder_id));
                self.patch_json(&patch_path, &json!({ "devices": devs }))?;
            }
            return Ok(());
        }

        let label = label.trim();
        let raw_path = raw_path.trim();
        if raw_path.is_empty() {
            return Err("Informe o caminho local onde a pasta será salva.".to_string());
        }

        let resolved_path = expand_tilde(raw_path);
        fs::create_dir_all(&resolved_path).map_err(|e| {
            format!(
                "Não foi possível criar a pasta {}: {e}",
                resolved_path.display()
            )
        })?;

        let status: ApiSystemStatus = self.get_json("/rest/system/status")?;
        let mut device_entries = Vec::new();
        if !status.my_id.is_empty() {
            device_entries.push(json!({ "deviceID": status.my_id }));
        }
        if !offered_by_device_id.is_empty() && offered_by_device_id != status.my_id {
            device_entries.push(json!({ "deviceID": offered_by_device_id }));
        }

        let mut folder_obj: Value = self
            .get_json("/rest/config/defaults/folder")
            .unwrap_or_else(|_| json!({}));

        let effective_label = if label.is_empty() { folder_id } else { label };
        if let Some(map) = folder_obj.as_object_mut() {
            map.insert("id".to_string(), json!(folder_id));
            map.insert("label".to_string(), json!(effective_label));
            map.insert(
                "path".to_string(),
                json!(resolved_path.to_string_lossy().to_string()),
            );
            map.insert("type".to_string(), json!(folder_type));
            map.insert("paused".to_string(), json!(false));
            map.insert("devices".to_string(), Value::Array(device_entries));
        }

        self.post_json("/rest/config/folders", &folder_obj)
    }

    pub fn pause_all_devices(&self) -> Result<(), String> {
        self.post_empty("/rest/system/pause")
    }

    pub fn resume_all_devices(&self) -> Result<(), String> {
        self.post_empty("/rest/system/resume")
    }

    pub fn update_options(&self, opts: &SyncthingOptions) -> Result<(), String> {
        self.patch_json(
            "/rest/config/options",
            &json!({
                "maxRecvKbps": opts.max_recv_kbps.max(0),
                "maxSendKbps": opts.max_send_kbps.max(0),
                "limitBandwidthInLan": opts.limit_bandwidth_in_lan,
                "globalAnnounceEnabled": opts.global_announce_enabled,
                "localAnnounceEnabled": opts.local_announce_enabled,
                "relaysEnabled": opts.relays_enabled,
                "natEnabled": opts.nat_enabled,
            }),
        )
    }

    pub fn restart_syncthing(&self) -> Result<(), String> {
        self.post_empty("/rest/system/restart")
    }

    pub fn clear_system_errors(&self) -> Result<(), String> {
        self.post_empty("/rest/system/error/clear")
    }

    pub fn fetch_recent_changes(&self) -> Result<Vec<RecentChangeEntry>, String> {
        let events: Vec<ApiDiskEvent> = self
            .get_json("/rest/events/disk?limit=60&timeout=0")
            .unwrap_or_default();
        let mut items: Vec<RecentChangeEntry> = events
            .into_iter()
            .rev()
            .map(|ev| {
                let action = match ev.data.action.as_str() {
                    "added" => "Adicionado",
                    "deleted" => "Removido",
                    "modified" => "Modificado",
                    _ => "Alterado",
                };
                let folder_label = if ev.data.label.trim().is_empty() {
                    ev.data.folder
                } else {
                    ev.data.label
                };
                RecentChangeEntry {
                    time: format_iso_timestamp(&ev.time),
                    folder_label,
                    action: action.to_string(),
                    path: ev.data.path,
                }
            })
            .collect();
        items.truncate(60);
        Ok(items)
    }

    pub fn fetch_system_logs(&self) -> Result<Vec<SystemLogEntry>, String> {
        let resp: ApiSystemLogs = self.get_json("/rest/system/log")?;
        let mut items: Vec<SystemLogEntry> = resp
            .messages
            .unwrap_or_default()
            .into_iter()
            .rev()
            .take(80)
            .map(|m| SystemLogEntry {
                when: format_iso_timestamp(&m.when),
                message: m.message.trim().to_string(),
            })
            .collect();
        items.truncate(80);
        Ok(items)
    }

    pub fn fetch_folder_details(
        &self,
        folder_id: &str,
        label: &str,
        folder_path: &str,
    ) -> Result<FolderDetails, String> {
        let encoded = url_encode(folder_id);
        let need_resp: ApiDbNeedResponse = self
            .get_json(&format!("/rest/db/need?folder={encoded}&perpage=25"))
            .unwrap_or_default();
        let errors_resp: ApiFolderErrorsResponse = self
            .get_json(&format!("/rest/folder/errors?folder={encoded}"))
            .unwrap_or_default();
        let stats_map: HashMap<String, ApiFolderStats> =
            self.get_json("/rest/stats/folder").unwrap_or_default();

        let mut needed_files = Vec::new();
        for item in need_resp.progress {
            needed_files.push(NeededFileEntry {
                name: item.name,
                size: item.size,
                stage: "Sincronizando".to_string(),
            });
        }
        for item in need_resp.queued {
            needed_files.push(NeededFileEntry {
                name: item.name,
                size: item.size,
                stage: "Na fila".to_string(),
            });
        }
        for item in need_resp.rest {
            needed_files.push(NeededFileEntry {
                name: item.name,
                size: item.size,
                stage: "Pendente".to_string(),
            });
        }

        let file_errors = errors_resp
            .errors
            .unwrap_or_default()
            .into_iter()
            .map(|e| FolderFileError {
                path: e.path,
                error: e.error,
            })
            .collect();

        let last_file_summary = stats_map
            .get(folder_id)
            .and_then(|s| {
                let fname = s.last_file.filename.trim();
                if fname.is_empty() {
                    None
                } else {
                    let verb = if s.last_file.deleted {
                        "Removido"
                    } else {
                        "Atualizado"
                    };
                    Some(format!("{verb}: {fname}"))
                }
            })
            .unwrap_or_else(|| "Nenhuma alteração recente registrada.".to_string());

        let resolved_root = expand_tilde(folder_path);
        let conflicts = scan_sync_conflicts(&resolved_root, 50);

        Ok(FolderDetails {
            folder_id: folder_id.to_string(),
            label: label.to_string(),
            path: folder_path.to_string(),
            last_file_summary,
            needed_files,
            file_errors,
            conflicts,
        })
    }
}

pub fn scan_sync_conflicts(root: &Path, max_results: usize) -> Vec<ConflictFile> {
    if !root.is_dir() || max_results == 0 {
        return Vec::new();
    }

    let mut conflicts = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back(root.to_path_buf());
    let mut visited_dirs = 0usize;
    const MAX_DIRS: usize = 4_000;

    while let Some(dir) = queue.pop_front() {
        if visited_dirs >= MAX_DIRS || conflicts.len() >= max_results {
            break;
        }
        visited_dirs += 1;

        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let file_name = entry.file_name();
            let name_str = file_name.to_string_lossy();

            let Ok(ft) = entry.file_type() else {
                continue;
            };

            if ft.is_dir() {
                if matches!(
                    name_str.as_ref(),
                    ".stversions" | ".stfolder" | ".git" | "node_modules" | "target"
                ) {
                    continue;
                }
                queue.push_back(path);
            } else if ft.is_file() && name_str.contains(".sync-conflict-") {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .to_string();
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                conflicts.push(ConflictFile {
                    relative_path: rel,
                    full_path: path,
                    size,
                });
                if conflicts.len() >= max_results {
                    break;
                }
            }
        }
    }

    conflicts.sort_by_key(|c| c.relative_path.to_lowercase());
    conflicts
}

pub fn delete_conflict_file(full_path: &Path) -> Result<(), String> {
    let name = full_path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    if !name.contains(".sync-conflict-") {
        return Err("Recusado: o arquivo não parece ser um arquivo .sync-conflict.".to_string());
    }
    if !full_path.is_file() {
        return Err("Arquivo de conflito não encontrado no disco.".to_string());
    }
    fs::remove_file(full_path)
        .map_err(|e| format!("Falha ao remover conflito {}: {e}", full_path.display()))
}

pub fn folder_type_from_index(idx: i32) -> &'static str {
    match idx {
        1 => "sendonly",
        2 => "receiveonly",
        _ => "sendreceive",
    }
}

pub fn folder_type_to_index(folder_type: &str) -> i32 {
    match folder_type {
        "sendonly" => 1,
        "receiveonly" => 2,
        _ => 0,
    }
}

pub fn compression_from_index(idx: i32) -> &'static str {
    match idx {
        1 => "always",
        2 => "never",
        _ => "metadata",
    }
}

pub fn compression_to_index(compression: &str) -> i32 {
    match compression {
        "always" => 1,
        "never" => 2,
        _ => 0,
    }
}

pub fn versioning_type_to_index(vtype: &str) -> i32 {
    match vtype {
        "trashcan" => 1,
        "simple" => 2,
        "staggered" => 3,
        _ => 0,
    }
}

fn extract_versioning_info(v: &ApiFolderVersioning) -> (String, String) {
    match v.vtype.as_str() {
        "trashcan" => {
            let days = v
                .params
                .get("cleanoutDays")
                .cloned()
                .unwrap_or_else(|| "0".to_string());
            ("trashcan".to_string(), days)
        }
        "simple" => {
            let keep = v
                .params
                .get("keep")
                .cloned()
                .unwrap_or_else(|| "5".to_string());
            ("simple".to_string(), keep)
        }
        "staggered" => {
            let secs = v
                .params
                .get("maxAge")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(365 * 86_400);
            let days = secs / 86_400;
            ("staggered".to_string(), days.to_string())
        }
        _ => (String::new(), String::new()),
    }
}

fn build_versioning_json(type_idx: i32, param: &str) -> Value {
    let trimmed = param.trim();
    match type_idx {
        1 => {
            let days = trimmed.parse::<u64>().unwrap_or(0).to_string();
            json!({
                "type": "trashcan",
                "params": { "cleanoutDays": days }
            })
        }
        2 => {
            let keep = trimmed.parse::<u64>().unwrap_or(5).max(1).to_string();
            json!({
                "type": "simple",
                "params": { "keep": keep }
            })
        }
        3 => {
            let days = trimmed.parse::<u64>().unwrap_or(365);
            let max_age_secs = (days.saturating_mul(86_400)).to_string();
            json!({
                "type": "staggered",
                "params": { "maxAge": max_age_secs }
            })
        }
        _ => json!({ "type": "", "params": {} }),
    }
}

pub fn slugify_folder_id(label: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "pasta-sync".to_string()
    } else {
        trimmed
    }
}

fn format_ureq_error(err: ureq::Error, base_url: &str) -> String {
    match err {
        ureq::Error::StatusCode(403) | ureq::Error::StatusCode(401) => {
            "API Key inválida ou não autorizada (HTTP 403). Verifique nas Configurações.".to_string()
        }
        ureq::Error::StatusCode(code) => {
            format!("Syncthing retornou erro HTTP {code}.")
        }
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => {
            format!("Não foi possível conectar ao Syncthing em {base_url}. O serviço está rodando?")
        }
        ureq::Error::Timeout(_) => {
            format!("Tempo limite esgotado ao conectar em {base_url}.")
        }
        other => format!("Erro de conexão com Syncthing: {other}"),
    }
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{byte:02X}");
            }
        }
    }
    out
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiSystemStatus {
    #[serde(rename = "myID", default)]
    my_id: String,
    #[serde(default)]
    uptime: u64,
}

#[derive(Debug, Deserialize, Default)]
struct ApiSystemVersion {
    #[serde(default)]
    version: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiConfigFolder {
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    path: String,
    #[serde(rename = "type", default)]
    folder_type: String,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    fs_watcher_enabled: bool,
    #[serde(default)]
    rescan_interval_s: u64,
    #[serde(default)]
    versioning: ApiFolderVersioning,
    #[serde(default)]
    devices: Vec<ApiFolderDeviceRef>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiFolderVersioning {
    #[serde(rename = "type", default)]
    vtype: String,
    #[serde(default)]
    params: HashMap<String, String>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiFolderIgnores {
    ignore: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiFolderDeviceRef {
    #[serde(rename = "deviceID", default)]
    device_id: String,
}

#[derive(Debug, Deserialize, Default)]
struct ApiPendingDevice {
    #[serde(default)]
    name: String,
    #[serde(default)]
    address: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiPendingFolderEntry {
    #[serde(default)]
    offered_by: HashMap<String, ApiPendingFolderOffer>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiPendingFolderOffer {
    #[serde(default)]
    label: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiConfigDevice {
    #[serde(rename = "deviceID", default)]
    device_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    addresses: Vec<String>,
    #[serde(default)]
    compression: String,
    #[serde(default)]
    auto_accept_folders: bool,
    #[serde(default)]
    introducer: bool,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiFolderStatus {
    #[serde(default)]
    state: String,
    #[serde(default)]
    global_bytes: u64,
    #[serde(default)]
    global_files: u64,
    #[serde(default)]
    in_sync_bytes: u64,
    #[serde(default)]
    need_bytes: u64,
    #[serde(default)]
    need_files: u64,
    #[serde(default)]
    receive_only_total_items: u64,
    #[serde(default)]
    error: String,
    #[serde(default)]
    errors: u64,
    #[serde(default)]
    pull_errors: u64,
}

#[derive(Debug, Deserialize, Default)]
struct ApiConnectionsResponse {
    #[serde(default)]
    total: ApiConnectionTotals,
    #[serde(default)]
    connections: HashMap<String, ApiDeviceConnection>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiConnectionTotals {
    #[serde(default)]
    in_bytes_total: u64,
    #[serde(default)]
    out_bytes_total: u64,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiDeviceConnection {
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    address: String,
    #[serde(rename = "type", default)]
    conn_type: String,
    #[serde(default)]
    client_version: String,
    #[serde(default)]
    in_bytes_total: u64,
    #[serde(default)]
    out_bytes_total: u64,
}

#[derive(Debug, Deserialize, Default)]
struct ApiSystemErrors {
    errors: Option<Vec<ApiErrorEntry>>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiErrorEntry {
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiConfigOptions {
    #[serde(default)]
    max_recv_kbps: i64,
    #[serde(default)]
    max_send_kbps: i64,
    #[serde(default)]
    limit_bandwidth_in_lan: bool,
    #[serde(default)]
    global_announce_enabled: bool,
    #[serde(default)]
    local_announce_enabled: bool,
    #[serde(default)]
    relays_enabled: bool,
    #[serde(default)]
    nat_enabled: bool,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiDeviceStats {
    #[serde(default)]
    last_seen: String,
}

#[derive(Debug, Deserialize, Default)]
struct ApiCompletionResponse {
    #[serde(default)]
    completion: f64,
}

#[derive(Debug, Deserialize, Default)]
struct ApiDiskEvent {
    #[serde(default)]
    time: String,
    #[serde(default)]
    data: ApiDiskEventData,
}

#[derive(Debug, Deserialize, Default)]
struct ApiDiskEventData {
    #[serde(default)]
    action: String,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize, Default)]
struct ApiSystemLogs {
    messages: Option<Vec<ApiSystemLogMessage>>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiSystemLogMessage {
    #[serde(default)]
    when: String,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize, Default)]
struct ApiDbNeedResponse {
    #[serde(default)]
    progress: Vec<ApiDbNeedItem>,
    #[serde(default)]
    queued: Vec<ApiDbNeedItem>,
    #[serde(default)]
    rest: Vec<ApiDbNeedItem>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiDbNeedItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Deserialize, Default)]
struct ApiFolderErrorsResponse {
    errors: Option<Vec<ApiFolderFileError>>,
}

#[derive(Debug, Deserialize, Default)]
struct ApiFolderFileError {
    #[serde(default)]
    path: String,
    #[serde(default)]
    error: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ApiFolderStats {
    #[serde(default)]
    last_file: ApiFolderLastFile,
}

#[derive(Debug, Deserialize, Default)]
struct ApiFolderLastFile {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    deleted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_folder_ids() {
        assert_eq!(url_encode("abc-123_def"), "abc-123_def");
        assert_eq!(url_encode("my folder/1"), "my%20folder%2F1");
    }

    #[test]
    fn slugifies_folder_labels() {
        assert_eq!(slugify_folder_id("Meus Documentos!"), "meus-documentos");
        assert_eq!(slugify_folder_id("  Sync_01 "), "sync-01");
        assert_eq!(slugify_folder_id("!!!"), "pasta-sync");
    }

    #[test]
    fn scans_and_safely_deletes_conflict_files() {
        let dir = std::env::temp_dir().join(format!("st-gui-test-{}", std::process::id()));
        let sub = dir.join("nested");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&sub).unwrap();

        let normal = dir.join("notes.txt");
        let conflict = sub.join("notes.sync-conflict-20261208-100000-ABCDEFG.txt");
        fs::write(&normal, "keep").unwrap();
        fs::write(&conflict, "dup").unwrap();

        let found = scan_sync_conflicts(&dir, 10);
        assert_eq!(found.len(), 1);
        assert!(found[0].relative_path.contains(".sync-conflict-"));

        // Safety check: refuses to delete non-conflict files
        assert!(delete_conflict_file(&normal).is_err());
        assert!(normal.is_file());

        // Deletes genuine conflict file
        assert!(delete_conflict_file(&conflict).is_ok());
        assert!(!conflict.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
