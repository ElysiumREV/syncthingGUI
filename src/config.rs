use directories::{BaseDirs, ProjectDirs};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloseBehavior {
    #[default]
    Ask,
    CloseGuiOnly,
    StopAndClose,
    MinimizeToTray,
}

impl CloseBehavior {
    pub fn to_index(self) -> i32 {
        match self {
            CloseBehavior::Ask => 0,
            CloseBehavior::CloseGuiOnly => 1,
            CloseBehavior::StopAndClose => 2,
            CloseBehavior::MinimizeToTray => 3,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => CloseBehavior::CloseGuiOnly,
            2 => CloseBehavior::StopAndClose,
            3 => CloseBehavior::MinimizeToTray,
            _ => CloseBehavior::Ask,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_include_prereleases() -> bool {
    env!("CARGO_PKG_VERSION").contains('-')
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub base_url: String,
    pub api_key: String,
    pub poll_interval_secs: u64,
    pub ignore_tls_errors: bool,
    #[serde(default)]
    pub close_behavior: CloseBehavior,
    #[serde(default)]
    pub setup_completed: bool,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default = "default_true")]
    pub check_updates_enabled: bool,
    #[serde(default = "default_include_prereleases")]
    pub include_prereleases: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:8384".to_string(),
            api_key: String::new(),
            poll_interval_secs: 2,
            ignore_tls_errors: true,
            close_behavior: CloseBehavior::Ask,
            setup_completed: false,
            notifications_enabled: true,
            check_updates_enabled: true,
            include_prereleases: default_include_prereleases(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredConfig {
    pub base_url: String,
    pub api_key: String,
    pub source_path: PathBuf,
    pub uses_tls: bool,
}

pub fn settings_file_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "syncthing-gui").map(|dirs| dirs.config_dir().join("settings.json"))
}

pub fn load_settings() -> (AppSettings, Option<String>, bool) {
    if let Some(path) = settings_file_path() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(mut settings) = serde_json::from_str::<AppSettings>(&content) {
                settings.base_url = normalize_base_url(&settings.base_url);
                settings.poll_interval_secs = settings.poll_interval_secs.clamp(1, 60);
                let should_show_wizard = !settings.setup_completed && settings.api_key.trim().is_empty();
                return (settings, None, should_show_wizard);
            }
        }
    }

    if let Some(discovered) = discover_syncthing_config() {
        let info = format!(
            "Configuração detectada em {}",
            discovered.source_path.display()
        );
        let has_key = !discovered.api_key.trim().is_empty();
        return (
            AppSettings {
                base_url: discovered.base_url,
                api_key: discovered.api_key,
                poll_interval_secs: 2,
                ignore_tls_errors: true,
                close_behavior: CloseBehavior::Ask,
                setup_completed: has_key,
                notifications_enabled: true,
                check_updates_enabled: true,
                include_prereleases: default_include_prereleases(),
            },
            Some(info),
            !has_key,
        );
    }

    // No settings.json AND no config.xml found: first-time setup!
    (AppSettings::default(), None, true)
}

pub fn default_sync_folder_path() -> String {
    if let Some(base) = BaseDirs::new() {
        return base.home_dir().join("Sync").to_string_lossy().to_string();
    }
    "~/Sync".to_string()
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_file_path()
        .ok_or_else(|| "Não foi possível determinar o diretório de configuração.".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Falha ao criar diretório de configuração: {e}"))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Falha ao serializar configuração: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Falha ao salvar configuração: {e}"))
}

pub fn candidate_config_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Ok(st_home) = std::env::var("SYNCTHING_HOME") {
        if !st_home.trim().is_empty() {
            paths.push(PathBuf::from(st_home).join("config.xml"));
        }
    }

    if let Ok(xdg_state) = std::env::var("XDG_STATE_HOME") {
        if !xdg_state.trim().is_empty() {
            paths.push(PathBuf::from(xdg_state).join("syncthing").join("config.xml"));
        }
    }

    if let Ok(xdg_config) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg_config.trim().is_empty() {
            paths.push(
                PathBuf::from(xdg_config)
                    .join("syncthing")
                    .join("config.xml"),
            );
        }
    }

    if let Some(base) = BaseDirs::new() {
        let home = base.home_dir();
        // Syncthing >= 1.27 default on Linux: ~/.local/state/syncthing
        paths.push(home.join(".local/state/syncthing/config.xml"));
        // Classic Linux default: ~/.config/syncthing
        paths.push(home.join(".config/syncthing/config.xml"));
        // Windows default: %LOCALAPPDATA%\Syncthing\config.xml
        paths.push(base.data_local_dir().join("Syncthing").join("config.xml"));
        // Fallback data/config dirs (macOS Application Support / Windows Roaming)
        paths.push(base.config_dir().join("Syncthing").join("config.xml"));
        paths.push(base.data_dir().join("Syncthing").join("config.xml"));
    }

    let mut deduped = Vec::new();
    for p in paths {
        if !deduped.contains(&p) {
            deduped.push(p);
        }
    }
    deduped
}

pub fn discover_syncthing_config() -> Option<DiscoveredConfig> {
    for path in candidate_config_paths() {
        if path.is_file() {
            if let Ok(xml) = fs::read_to_string(&path) {
                if let Some(cfg) = parse_syncthing_config_xml(&xml, &path) {
                    return Some(cfg);
                }
            }
        }
    }
    None
}

pub fn parse_syncthing_config_xml(xml: &str, source_path: &Path) -> Option<DiscoveredConfig> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let gui_node = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "gui")?;

    let uses_tls = gui_node
        .attribute("tls")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let raw_address = gui_node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "address")
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("127.0.0.1:8384");

    let api_key = gui_node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "apikey")
        .and_then(|n| n.text())
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let base_url = address_to_url(raw_address, uses_tls);

    Some(DiscoveredConfig {
        base_url,
        api_key,
        source_path: source_path.to_path_buf(),
        uses_tls,
    })
}

pub fn address_to_url(raw_address: &str, uses_tls: bool) -> String {
    let trimmed = raw_address.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }

    let scheme = if uses_tls { "https" } else { "http" };
    let host_port = if let Some(port) = trimmed.strip_prefix(':') {
        format!("127.0.0.1:{port}")
    } else if let Some(rest) = trimmed.strip_prefix("0.0.0.0:") {
        format!("127.0.0.1:{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("[::]:") {
        format!("127.0.0.1:{rest}")
    } else if trimmed == "0.0.0.0" || trimmed == "[::]" || trimmed.is_empty() {
        "127.0.0.1:8384".to_string()
    } else {
        trimmed.to_string()
    };

    format!("{scheme}://{host_port}")
}

pub fn normalize_base_url(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "http://127.0.0.1:8384".to_string();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        if let Some(base) = BaseDirs::new() {
            return base.home_dir().join(rest);
        }
    } else if path == "~" {
        if let Some(base) = BaseDirs::new() {
            return base.home_dir().to_path_buf();
        }
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_syncthing_xml() {
        let xml = r#"
        <configuration version="37">
            <gui enabled="true" tls="false" debugging="false">
                <address>127.0.0.1:8384</address>
                <apikey>abc123XYZ</apikey>
            </gui>
        </configuration>
        "#;
        let parsed = parse_syncthing_config_xml(xml, Path::new("/tmp/config.xml")).unwrap();
        assert_eq!(parsed.base_url, "http://127.0.0.1:8384");
        assert_eq!(parsed.api_key, "abc123XYZ");
        assert!(!parsed.uses_tls);
    }

    #[test]
    fn parses_tls_and_wildcard_bind_address() {
        let xml = r#"
        <configuration version="37">
            <gui enabled="true" tls="true">
                <address>0.0.0.0:9090</address>
                <apikey>  secret-key  </apikey>
            </gui>
        </configuration>
        "#;
        let parsed = parse_syncthing_config_xml(xml, Path::new("/tmp/config.xml")).unwrap();
        assert_eq!(parsed.base_url, "https://127.0.0.1:9090");
        assert_eq!(parsed.api_key, "secret-key");
        assert!(parsed.uses_tls);
    }

    #[test]
    fn normalizes_user_urls() {
        assert_eq!(normalize_base_url("127.0.0.1:8384/"), "http://127.0.0.1:8384");
        assert_eq!(
            normalize_base_url("https://localhost:8384/"),
            "https://localhost:8384"
        );
        assert_eq!(normalize_base_url(""), "http://127.0.0.1:8384");
    }
}
