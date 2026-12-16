use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
const APP_ICON_SVG: &str = include_str!("../assets/syncthing-gui.svg");

pub fn send_notification(title: &str, body: &str, urgent: bool) {
    let title = title.to_string();
    let body = body.to_string();

    std::thread::spawn(move || {
        #[cfg(target_os = "linux")]
        {
            let urgency = if urgent { "critical" } else { "normal" };
            let _ = Command::new("notify-send")
                .args([
                    "--app-name=Syncthing GUI",
                    "--icon=syncthing-gui",
                    &format!("--urgency={urgency}"),
                    &title,
                    &body,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let _ = urgent;
            let safe_title = title.replace('\'', "''");
            let safe_body = body.replace('\'', "''");
            let script = format!(
                "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
                 $template = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
                 $nodes = $template.GetElementsByTagName('text'); \
                 $nodes.Item(0).AppendChild($template.CreateTextNode('{safe_title}')) > $null; \
                 $nodes.Item(1).AppendChild($template.CreateTextNode('{safe_body}')) > $null; \
                 $toast = [Windows.UI.Notifications.ToastNotification]::new($template); \
                 [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Syncthing GUI').Show($toast)"
            );
            let _ = Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }

        #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
        {
            let _ = (title, body, urgent);
        }
    });
}

pub fn desktop_entry_supported() -> bool {
    cfg!(target_os = "linux")
}

#[cfg(target_os = "linux")]
pub fn linux_user_bin_path() -> Option<std::path::PathBuf> {
    let base = directories::BaseDirs::new()?;
    let bin_dir = base
        .executable_dir()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| base.home_dir().join(".local").join("bin"));
    Some(bin_dir.join("syncthing-gui"))
}

pub fn desktop_entry_installed() -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Some(base) = directories::BaseDirs::new() {
            let has_desktop = base
                .data_local_dir()
                .join("applications")
                .join("syncthing-gui.desktop")
                .is_file();
            let has_bin = linux_user_bin_path().map(|p| p.is_file()).unwrap_or(false);
            return has_desktop && has_bin;
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn install_linux_desktop_entry() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let base = directories::BaseDirs::new()
            .ok_or_else(|| "Não foi possível localizar o diretório do usuário.".to_string())?;
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("Não foi possível localizar o executável atual: {e}"))?;
        let current_canon = fs::canonicalize(&current_exe).unwrap_or(current_exe);

        let target_bin = linux_user_bin_path()
            .ok_or_else(|| "Não foi possível determinar ~/.local/bin.".to_string())?;
        let bin_dir = target_bin
            .parent()
            .ok_or_else(|| "Diretório ~/.local/bin inválido.".to_string())?;

        fs::create_dir_all(bin_dir)
            .map_err(|e| format!("Falha ao criar {}: {e}", bin_dir.display()))?;

        let target_canon = fs::canonicalize(&target_bin).unwrap_or_else(|_| target_bin.clone());
        if current_canon != target_canon {
            let tmp_bin = bin_dir.join(".syncthing-gui.install.tmp");
            let _ = fs::remove_file(&tmp_bin);
            fs::copy(&current_canon, &tmp_bin)
                .map_err(|e| format!("Falha ao copiar binário para {}: {e}", bin_dir.display()))?;
            fs::set_permissions(&tmp_bin, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("Falha ao definir permissão de execução: {e}"))?;
            fs::rename(&tmp_bin, &target_bin).map_err(|e| {
                let _ = fs::remove_file(&tmp_bin);
                format!("Falha ao instalar em {}: {e}", target_bin.display())
            })?;
        }

        let apps_dir = base.data_local_dir().join("applications");
        let icons_dir = base
            .data_local_dir()
            .join("icons")
            .join("hicolor")
            .join("scalable")
            .join("apps");

        fs::create_dir_all(&apps_dir)
            .map_err(|e| format!("Falha ao criar {}: {e}", apps_dir.display()))?;
        fs::create_dir_all(&icons_dir)
            .map_err(|e| format!("Falha ao criar {}: {e}", icons_dir.display()))?;

        let icon_path = icons_dir.join("syncthing-gui.svg");
        fs::write(&icon_path, APP_ICON_SVG)
            .map_err(|e| format!("Falha ao gravar ícone em {}: {e}", icon_path.display()))?;

        let exe_str = target_bin.to_string_lossy();
        let desktop_content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Syncthing GUI\n\
             GenericName=Gerenciador de Sincronização\n\
             Comment=Interface leve em Rust e Slint para o Syncthing\n\
             Exec=\"{exe_str}\"\n\
             Icon=syncthing-gui\n\
             Terminal=false\n\
             Categories=Network;FileTransfer;Utility;\n\
             Keywords=syncthing;sync;files;backup;\n\
             StartupWMClass=syncthing-gui\n"
        );

        let desktop_path = apps_dir.join("syncthing-gui.desktop");
        fs::write(&desktop_path, desktop_content)
            .map_err(|e| format!("Falha ao gravar {}: {e}", desktop_path.display()))?;

        let _ = Command::new("update-desktop-database")
            .arg(&apps_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        let _ = Command::new("gtk-update-icon-cache")
            .args(["-f", "-t"])
            .arg(base.data_local_dir().join("icons").join("hicolor"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        Ok(format!(
            "Instalado sem sudo em {} e atalho criado em {}!",
            target_bin.display(),
            desktop_path.display()
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Instalação de usuário (~/.local/bin) disponível apenas no Linux.".to_string())
    }
}

pub fn uninstall_linux_user_app() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        use std::fs;
        let base = directories::BaseDirs::new()
            .ok_or_else(|| "Não foi possível localizar o diretório do usuário.".to_string())?;
        let mut removed = Vec::new();

        if let Some(bin_path) = linux_user_bin_path() {
            if bin_path.exists() {
                fs::remove_file(&bin_path)
                    .map_err(|e| format!("Falha ao remover {}: {e}", bin_path.display()))?;
                removed.push(bin_path.display().to_string());
            }
        }

        let desktop_path = base
            .data_local_dir()
            .join("applications")
            .join("syncthing-gui.desktop");
        if desktop_path.exists() {
            fs::remove_file(&desktop_path)
                .map_err(|e| format!("Falha ao remover {}: {e}", desktop_path.display()))?;
            removed.push(desktop_path.display().to_string());
        }

        let icon_path = base
            .data_local_dir()
            .join("icons")
            .join("hicolor")
            .join("scalable")
            .join("apps")
            .join("syncthing-gui.svg");
        if icon_path.exists() {
            fs::remove_file(&icon_path)
                .map_err(|e| format!("Falha ao remover {}: {e}", icon_path.display()))?;
            removed.push(icon_path.display().to_string());
        }

        if removed.is_empty() {
            Ok("Nenhum arquivo de instalação de usuário encontrado.".to_string())
        } else {
            Ok(format!("Removido: {}", removed.join(", ")))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Desinstalação de usuário disponível apenas no Linux.".to_string())
    }
}
