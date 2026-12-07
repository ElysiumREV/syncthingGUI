use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServiceStatus {
    pub available: bool,
    pub active: bool,
    pub active_state: String,
    pub enabled: bool,
    pub unit_file_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvironmentCheck {
    pub binary_installed: bool,
    pub binary_version: String,
    pub config_exists: bool,
    pub config_path: String,
    pub service: ServiceStatus,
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

pub fn syncthing_binary_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let mut list = vec!["syncthing".to_string()];
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            list.push(format!("{local}\\Programs\\Syncthing\\syncthing.exe"));
            list.push(format!("{local}\\Syncthing\\syncthing.exe"));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            list.push(format!("{pf}\\Syncthing\\syncthing.exe"));
        }
        list
    }
    #[cfg(not(target_os = "windows"))]
    {
        vec![
            "syncthing".to_string(),
            "/usr/bin/syncthing".to_string(),
            "/usr/local/bin/syncthing".to_string(),
        ]
    }
}

pub fn find_syncthing_binary() -> Option<(String, String)> {
    for candidate in syncthing_binary_candidates() {
        let mut cmd = Command::new(&candidate);
        cmd.arg("--version");
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let first_line = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let short_ver = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or(&first_line)
                    .to_string();
                return Some((candidate, short_ver));
            }
        }
    }
    None
}

pub fn check_environment() -> EnvironmentCheck {
    let (binary_installed, binary_version) = match find_syncthing_binary() {
        Some((_, ver)) => (true, ver),
        None => (false, String::new()),
    };

    let (config_exists, config_path) = match crate::config::discover_syncthing_config() {
        Some(cfg) => (true, cfg.source_path.display().to_string()),
        None => (false, String::new()),
    };

    let service = query_status();

    EnvironmentCheck {
        binary_installed,
        binary_version,
        config_exists,
        config_path,
        service,
    }
}

pub fn install_hint_text() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        "Instale no Arch/CachyOS com: sudo pacman -S syncthing"
    }
    #[cfg(target_os = "windows")]
    {
        "Instale no Windows com: winget install Syncthing.Syncthing"
    }
    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    {
        "Instale o Syncthing pelo gerenciador de pacotes do sistema ou em syncthing.net"
    }
}

pub fn generate_initial_config() -> Result<(), String> {
    let Some((bin, _)) = find_syncthing_binary() else {
        return Err(format!(
            "Binário 'syncthing' não encontrado. {}",
            install_hint_text()
        ));
    };

    let mut cmd = Command::new(&bin);
    cmd.arg("generate");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Falha ao executar 'syncthing generate': {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            Err("Falha ao inicializar a configuração do Syncthing.".to_string())
        } else {
            Err(format!("syncthing generate: {stderr}"))
        }
    }
}

pub fn start_syncthing_daemon() -> Result<(), String> {
    let status = query_status();
    if status.available {
        return start_service();
    }

    let Some((bin, _)) = find_syncthing_binary() else {
        return Err(format!(
            "Binário 'syncthing' não encontrado. {}",
            install_hint_text()
        ));
    };

    let mut cmd = Command::new(&bin);
    cmd.args(["serve", "--no-browser"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_0008); // CREATE_NO_WINDOW | DETACHED_PROCESS
    }

    cmd.spawn()
        .map_err(|e| format!("Falha ao iniciar o processo syncthing: {e}"))?;
    Ok(())
}

pub fn open_folder_in_file_manager(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("A pasta não existe no disco: {}", path.display()));
    }

    #[cfg(target_os = "linux")]
    {
        let mime_default = Command::new("xdg-mime")
            .args(["query", "default", "inode/directory"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();

        // Ignore kitty-open.desktop which claims inode/directory by default on Arch
        // when no explicit graphical file manager is configured in mimeapps.list.
        let has_usable_mime_default =
            !mime_default.is_empty() && !mime_default.eq_ignore_ascii_case("kitty-open.desktop");

        if has_usable_mime_default {
            for (bin, prefix) in [("gio", &["open"][..]), ("xdg-open", &[][..])] {
                if spawn_detached(bin, prefix, path) {
                    return Ok(());
                }
            }
        }

        for fm in [
            "dolphin",
            "thunar",
            "nautilus",
            "nemo",
            "pcmanfm-qt",
            "pcmanfm",
            "cosmic-files",
            "caja",
        ] {
            if spawn_detached(fm, &[], path) {
                return Ok(());
            }
        }

        for (bin, prefix) in [("gio", &["open"][..]), ("xdg-open", &[][..])] {
            if spawn_detached(bin, prefix, path) {
                return Ok(());
            }
        }

        Err(format!(
            "Nenhum gerenciador de arquivos encontrado para abrir {}.",
            path.display()
        ))
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Falha ao abrir Explorer em {}: {e}", path.display()))?;
        Ok(())
    }

    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    {
        Command::new("open")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Falha ao abrir pasta {}: {e}", path.display()))?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn spawn_detached(bin: &str, prefix_args: &[&str], target: &Path) -> bool {
    Command::new(bin)
        .args(prefix_args)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let tools: &[(&str, &[&str])] = &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ];
        for (bin, args) in tools {
            if let Ok(mut child) = Command::new(bin)
                .args(*args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                if let Ok(status) = child.wait() {
                    if status.success() {
                        return Ok(());
                    }
                }
            }
        }
        Err("Instale 'wl-clipboard' (wl-copy) ou copie manualmente do campo.".to_string())
    }

    #[cfg(target_os = "windows")]
    {
        let mut child = Command::new("clip")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Falha ao copiar para a área de transferência: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        child
            .wait()
            .map_err(|e| format!("Falha ao copiar para a área de transferência: {e}"))?;
        Ok(())
    }

    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    {
        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Falha ao copiar: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        Ok(())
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

#[cfg(any(target_os = "linux", test))]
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
