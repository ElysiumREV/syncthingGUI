#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod format;
mod syncthing;
mod worker;

use config::{expand_tilde, load_settings, normalize_base_url, AppSettings};
use slint::ComponentHandle;
use worker::{spawn_worker, WorkerCommand};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let (initial_settings, initial_notice) = load_settings();

    ui.set_settings_url(initial_settings.base_url.clone().into());
    ui.set_settings_api_key(initial_settings.api_key.clone().into());
    ui.set_settings_poll_secs(initial_settings.poll_interval_secs.to_string().into());
    ui.set_settings_ignore_tls(initial_settings.ignore_tls_errors);

    let (tx, worker_handle) = spawn_worker(ui.as_weak(), initial_settings, initial_notice);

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
                };
                let _ = tx.send(WorkerCommand::UpdateSettings(new_settings));
            }
        });
    }

    let result = ui.run();
    let _ = tx.send(WorkerCommand::Shutdown);
    let _ = worker_handle.join();
    result
}
