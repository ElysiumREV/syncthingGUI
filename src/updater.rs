use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use ureq::tls::{TlsConfig, TlsProvider};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/ElysiumREV/syncthingGUI/releases";
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/ElysiumREV/syncthingGUI/releases?per_page=10";
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub tag: String,
    pub release_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub checksums_url: Option<String>,
    pub prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckResult {
    Available(UpdateInfo),
    UpToDate { current_version: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PreId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Num(u64),
    AlphaNum(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreId::Num(a), PreId::Num(b)) => a.cmp(b),
            (PreId::Num(_), PreId::AlphaNum(_)) => Ordering::Less,
            (PreId::AlphaNum(_), PreId::Num(_)) => Ordering::Greater,
            (PreId::AlphaNum(a), PreId::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.prerelease.cmp(&other.prerelease),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl SemVer {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw
            .trim()
            .trim_start_matches('v')
            .trim_start_matches('V');
        let without_build = trimmed.split('+').next()?;
        let (core, pre_str) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };

        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next()?.parse::<u64>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }

        let prerelease = match pre_str {
            Some(p) if !p.is_empty() => p
                .split('.')
                .map(|seg| match seg.parse::<u64>() {
                    Ok(n) => PreId::Num(n),
                    Err(_) => PreId::AlphaNum(seg.to_string()),
                })
                .collect(),
            _ => Vec::new(),
        };

        Some(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn expected_asset_suffix() -> Option<&'static str> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("-linux-x86_64.tar.gz")
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("-windows-x86_64.zip")
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        None
    }
}

pub fn current_exe_info() -> (bool, PathBuf) {
    let exe = match std::env::current_exe() {
        Ok(p) => fs::canonicalize(&p).unwrap_or(p),
        Err(_) => return (false, PathBuf::new()),
    };

    if expected_asset_suffix().is_none() {
        return (false, exe);
    }

    let writable = exe
        .parent()
        .map(dir_is_writable)
        .unwrap_or(false);

    (writable, exe)
}

fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".syncthing-gui-write-probe-{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn cleanup_old_binary() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };

    #[cfg(target_os = "linux")]
    {
        let _ = fs::remove_file(dir.join(".syncthing-gui.update.tmp"));
    }

    #[cfg(target_os = "windows")]
    {
        let old_path = windows_old_exe_path(&exe);
        if old_path.exists() {
            for _ in 0..5 {
                if fs::remove_file(&old_path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        let _ = fs::remove_file(windows_new_exe_path(&exe));
        let _ = dir;
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = dir;
    }
}

#[cfg(target_os = "windows")]
fn windows_old_exe_path(exe: &Path) -> PathBuf {
    let mut name = exe
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("syncthing-gui.exe"));
    name.push(".old");
    exe.with_file_name(name)
}

#[cfg(target_os = "windows")]
fn windows_new_exe_path(exe: &Path) -> PathBuf {
    let mut name = exe
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("syncthing-gui.exe"));
    name.push(".new");
    exe.with_file_name(name)
}

fn build_http_agent(timeout_secs: u64) -> ureq::Agent {
    let tls_config = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .tls_config(tls_config)
        .http_status_as_error(false)
        .build();
    config.into()
}

fn user_agent() -> String {
    format!("syncthing-gui/{CURRENT_VERSION}")
}

pub fn check_for_update(include_prereleases: bool) -> Result<UpdateCheckResult, String> {
    let suffix = expected_asset_suffix()
        .ok_or_else(|| "Auto-atualização não suportada nesta arquitetura.".to_string())?;
    let current_ver = SemVer::parse(CURRENT_VERSION)
        .ok_or_else(|| format!("Versão atual inválida: {CURRENT_VERSION}"))?;

    let agent = build_http_agent(15);
    let mut resp = agent
        .get(RELEASES_API_URL)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Falha ao consultar GitHub Releases: {e}"))?;

    let status = resp.status().as_u16();
    if status == 404 {
        return Err(
            "Não foi possível consultar releases no GitHub (repositório privado ou sem releases)."
                .to_string(),
        );
    }
    if status == 403 {
        return Err(
            "Limite de consultas da API do GitHub atingido. Tente novamente mais tarde."
                .to_string(),
        );
    }
    if !(200..300).contains(&status) {
        return Err(format!("GitHub retornou HTTP {status} ao buscar atualizações."));
    }

    let releases: Vec<GithubRelease> = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("Resposta inválida da API de releases: {e}"))?;

    let mut best: Option<(SemVer, UpdateInfo)> = None;

    for rel in releases {
        if rel.draft {
            continue;
        }
        if rel.prerelease && !include_prereleases {
            continue;
        }
        let Some(ver) = SemVer::parse(&rel.tag_name) else {
            continue;
        };
        let Some(asset) = rel.assets.iter().find(|a| a.name.ends_with(suffix)) else {
            continue;
        };
        let checksums_url = rel
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
            .map(|a| a.browser_download_url.clone());

        let is_newer = best
            .as_ref()
            .map(|(best_ver, _)| ver > *best_ver)
            .unwrap_or(true);
        if is_newer {
            best = Some((
                ver,
                UpdateInfo {
                    tag: rel.tag_name,
                    release_url: rel.html_url,
                    asset_name: asset.name.clone(),
                    asset_url: asset.browser_download_url.clone(),
                    checksums_url,
                    prerelease: rel.prerelease,
                },
            ));
        }
    }

    match best {
        Some((best_ver, info)) if best_ver > current_ver => {
            Ok(UpdateCheckResult::Available(info))
        }
        _ => Ok(UpdateCheckResult::UpToDate {
            current_version: CURRENT_VERSION.to_string(),
        }),
    }
}

pub fn download_and_apply_update(info: &UpdateInfo) -> Result<PathBuf, String> {
    let (writable, current_exe) = current_exe_info();
    if !writable {
        return Err(format!(
            "O executável atual ({}) não tem permissão de escrita do usuário. Atualize pelo gerenciador de pacotes ou instale em ~/.local/bin.",
            current_exe.display()
        ));
    }

    let checksums_url = info.checksums_url.as_deref().ok_or_else(|| {
        "Esta release não possui SHA256SUMS.txt — atualização automática abortada por segurança."
            .to_string()
    })?;

    let agent = build_http_agent(120);

    // 1. Download SHA256SUMS.txt
    let mut sum_resp = agent
        .get(checksums_url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| format!("Falha ao baixar SHA256SUMS.txt: {e}"))?;
    let sum_status = sum_resp.status().as_u16();
    if !(200..300).contains(&sum_status) {
        return Err(format!("Falha ao baixar SHA256SUMS.txt (HTTP {sum_status})."));
    }
    let sums_text = sum_resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Falha ao ler SHA256SUMS.txt: {e}"))?;

    let expected_hash = parse_sha256sums(&sums_text, &info.asset_name).ok_or_else(|| {
        format!(
            "Hash SHA-256 de '{}' não encontrado em SHA256SUMS.txt.",
            info.asset_name
        )
    })?;

    // 2. Download archive with size cap
    let mut asset_resp = agent
        .get(&info.asset_url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| format!("Falha ao baixar {}: {e}", info.asset_name))?;
    let asset_status = asset_resp.status().as_u16();
    if !(200..300).contains(&asset_status) {
        return Err(format!(
            "Falha ao baixar {} (HTTP {asset_status}).",
            info.asset_name
        ));
    }

    let mut archive_bytes = Vec::new();
    asset_resp
        .body_mut()
        .as_reader()
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut archive_bytes)
        .map_err(|e| format!("Falha durante o download da atualização: {e}"))?;

    if archive_bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err("Arquivo de atualização excede o limite de segurança de 64 MB.".to_string());
    }

    // 3. Verify SHA-256 integrity
    let actual_hash = sha256_hex(&archive_bytes);
    if !actual_hash.eq_ignore_ascii_case(&expected_hash) {
        return Err(format!(
            "Falha na verificação SHA-256! Esperado {}, obtido {}. Atualização cancelada.",
            &expected_hash[..12.min(expected_hash.len())],
            &actual_hash[..12.min(actual_hash.len())]
        ));
    }

    // 4. Extract and atomically swap executable
    apply_verified_archive(&archive_bytes, &current_exe)?;

    Ok(current_exe)
}

fn apply_verified_archive(archive_bytes: &[u8], current_exe: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;

        let dir = current_exe
            .parent()
            .ok_or_else(|| "Diretório do executável inválido.".to_string())?;
        let tmp_path = dir.join(".syncthing-gui.update.tmp");
        let _ = fs::remove_file(&tmp_path);

        let gz = flate2::read::GzDecoder::new(archive_bytes);
        let mut archive = tar::Archive::new(gz);
        let entries = archive
            .entries()
            .map_err(|e| format!("Falha ao abrir arquivo tar.gz: {e}"))?;

        let mut extracted = false;
        for entry_res in entries {
            let mut entry =
                entry_res.map_err(|e| format!("Entrada corrompida no tar.gz: {e}"))?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let Ok(path) = entry.path() else {
                continue;
            };
            if path.file_name().and_then(|n| n.to_str()) == Some("syncthing-gui") {
                let mut out = fs::File::create(&tmp_path)
                    .map_err(|e| format!("Falha ao criar arquivo temporário: {e}"))?;
                std::io::copy(&mut entry, &mut out)
                    .map_err(|e| format!("Falha ao extrair novo binário: {e}"))?;
                out.sync_all()
                    .map_err(|e| format!("Falha ao sincronizar binário em disco: {e}"))?;
                extracted = true;
                break;
            }
        }

        if !extracted {
            let _ = fs::remove_file(&tmp_path);
            return Err("Binário 'syncthing-gui' não encontrado dentro do pacote .tar.gz.".to_string());
        }

        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Falha ao definir permissão de execução: {e}"))?;

        fs::rename(&tmp_path, current_exe).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("Falha ao substituir o executável atual: {e}")
        })?;

        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let cursor = std::io::Cursor::new(archive_bytes);
        let mut archive = zip::ZipArchive::new(cursor)
            .map_err(|e| format!("Falha ao abrir arquivo .zip: {e}"))?;

        let new_path = windows_new_exe_path(current_exe);
        let old_path = windows_old_exe_path(current_exe);
        let _ = fs::remove_file(&new_path);

        let mut extracted = false;
        for idx in 0..archive.len() {
            let mut file = archive
                .by_index(idx)
                .map_err(|e| format!("Entrada corrompida no .zip: {e}"))?;
            if file.is_dir() {
                continue;
            }
            let file_name = Path::new(file.name())
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            if file_name.eq_ignore_ascii_case("syncthing-gui.exe") {
                let mut out = fs::File::create(&new_path)
                    .map_err(|e| format!("Falha ao criar arquivo temporário: {e}"))?;
                std::io::copy(&mut file, &mut out)
                    .map_err(|e| format!("Falha ao extrair novo executável: {e}"))?;
                out.sync_all()
                    .map_err(|e| format!("Falha ao gravar executável em disco: {e}"))?;
                extracted = true;
                break;
            }
        }

        if !extracted {
            let _ = fs::remove_file(&new_path);
            return Err(
                "Executável 'syncthing-gui.exe' não encontrado dentro do pacote .zip.".to_string(),
            );
        }

        let _ = fs::remove_file(&old_path);
        fs::rename(current_exe, &old_path).map_err(|e| {
            let _ = fs::remove_file(&new_path);
            format!("Falha ao mover executável atual para backup: {e}")
        })?;

        if let Err(e) = fs::rename(&new_path, current_exe) {
            let _ = fs::rename(&old_path, current_exe);
            let _ = fs::remove_file(&new_path);
            return Err(format!("Falha ao instalar novo executável: {e}"));
        }

        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (archive_bytes, current_exe);
        Err("Auto-atualização suportada apenas no Linux e Windows.".to_string())
    }
}

pub fn parse_sha256sums(content: &str, asset_name: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*').trim_start_matches("./");
        let base_name = Path::new(name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(name);
        if base_name == asset_name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_semver_with_prereleases() {
        let a2 = SemVer::parse("v0.1.0-alpha.2").unwrap();
        let a3 = SemVer::parse("0.1.0-alpha.3").unwrap();
        let a10 = SemVer::parse("v0.1.0-alpha.10").unwrap();
        let b1 = SemVer::parse("v0.1.0-beta.1").unwrap();
        let stable = SemVer::parse("v0.1.0").unwrap();
        let next = SemVer::parse("0.2.0").unwrap();

        assert!(a2 < a3);
        assert!(a3 < a10);
        assert!(a10 < b1);
        assert!(b1 < stable);
        assert!(stable < next);
    }

    #[test]
    fn parses_sha256sums_lines() {
        let sample = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  syncthing-gui-v0.1.0-linux-x86_64.tar.gz
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *./syncthing-gui-v0.1.0-windows-x86_64.zip
";
        assert_eq!(
            parse_sha256sums(sample, "syncthing-gui-v0.1.0-linux-x86_64.tar.gz").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256sums(sample, "syncthing-gui-v0.1.0-windows-x86_64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256sums(sample, "missing.tar.gz"), None);
    }

    #[test]
    fn computes_known_sha256_digest() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn builds_http_agent_with_native_tls() {
        let _agent = build_http_agent(5);
    }
}
