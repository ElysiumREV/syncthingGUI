#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServiceStatus {
    pub available: bool,
    pub active: bool,
    pub active_state: String,
    pub enabled: bool,
    pub unit_file_state: String,
}

impl ServiceStatus {
    pub fn state_label(&self) -> &'static str {
        if !self.available {
            return "Indisponível";
        }
        match self.active_state.as_str() {
            "active" => "Ativo",
            "activating" => "Iniciando",
            "reloading" => "Recarregando",
            "deactivating" => "Parando",
            "failed" => "Falhou",
            "inactive" => "Parado",
            _ => "Desconhecido",
        }
    }
}

pub fn query_status() -> ServiceStatus {
    #[cfg(target_os = "linux")]
    {
        linux::query_status()
    }
    #[cfg(not(target_os = "linux"))]
    {
        ServiceStatus::default()
    }
}

pub fn start_service() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::run_systemctl(&["start", "syncthing.service"])
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Controle via systemd disponível apenas no Linux.".to_string())
    }
}

pub fn stop_service() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::run_systemctl(&["stop", "syncthing.service"])
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Controle via systemd disponível apenas no Linux.".to_string())
    }
}

pub fn restart_service() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::run_systemctl(&["restart", "syncthing.service"])
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Controle via systemd disponível apenas no Linux.".to_string())
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let action = if enabled { "enable" } else { "disable" };
        linux::run_systemctl(&[action, "syncthing.service"])
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enabled;
        Err("Autostart via systemd disponível apenas no Linux.".to_string())
    }
}

pub fn parse_systemctl_show(output: &str) -> ServiceStatus {
    let mut load_state = String::new();
    let mut active_state = String::new();
    let mut unit_file_state = String::new();

    for line in output.lines() {
        if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "LoadState" => load_state = value.trim().to_string(),
                "ActiveState" => active_state = value.trim().to_string(),
                "UnitFileState" => unit_file_state = value.trim().to_string(),
                _ => {}
            }
        }
    }

    let available = load_state == "loaded";
    let active = matches!(active_state.as_str(), "active" | "activating" | "reloading");
    let enabled = matches!(
        unit_file_state.as_str(),
        "enabled" | "enabled-runtime" | "linked" | "alias"
    );

    ServiceStatus {
        available,
        active,
        active_state,
        enabled,
        unit_file_state,
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{parse_systemctl_show, ServiceStatus};
    use std::process::Command;

    pub fn query_status() -> ServiceStatus {
        let output = Command::new("systemctl")
            .args([
                "--user",
                "show",
                "syncthing.service",
                "--property=LoadState,ActiveState,UnitFileState",
            ])
            .output();

        let Ok(out) = output else {
            return ServiceStatus::default();
        };

        if !out.status.success() {
            return ServiceStatus::default();
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        parse_systemctl_show(&stdout)
    }

    pub fn run_systemctl(args: &[&str]) -> Result<(), String> {
        let mut cmd = Command::new("systemctl");
        cmd.arg("--user").args(args);

        let output = cmd
            .output()
            .map_err(|e| format!("Falha ao executar systemctl --user: {e}"))?;

        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if stderr.is_empty() {
                Err(format!(
                    "systemctl --user {} falhou (código {:?}).",
                    args.join(" "),
                    output.status.code()
                ))
            } else {
                Err(format!("systemd: {stderr}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_loaded_active_enabled_unit() {
        let out = "LoadState=loaded\nActiveState=active\nUnitFileState=enabled\n";
        let status = parse_systemctl_show(out);
        assert!(status.available);
        assert!(status.active);
        assert!(status.enabled);
        assert_eq!(status.state_label(), "Ativo");
    }

    #[test]
    fn parses_loaded_inactive_disabled_unit() {
        let out = "LoadState=loaded\nActiveState=inactive\nUnitFileState=disabled\n";
        let status = parse_systemctl_show(out);
        assert!(status.available);
        assert!(!status.active);
        assert!(!status.enabled);
        assert_eq!(status.state_label(), "Parado");
    }

    #[test]
    fn parses_missing_unit() {
        let out = "LoadState=not-found\nActiveState=inactive\nUnitFileState=\n";
        let status = parse_systemctl_show(out);
        assert!(!status.available);
        assert!(!status.active);
        assert!(!status.enabled);
        assert_eq!(status.state_label(), "Indisponível");
    }
}
