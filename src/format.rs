pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }

    let mut value = bytes as f64;
    let mut unit_idx = 0;
    while value >= 1024.0 && unit_idx < UNITS.len() - 1 {
        value /= 1024.0;
        unit_idx += 1;
    }

    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit_idx])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit_idx])
    } else {
        format!("{value:.2} {}", UNITS[unit_idx])
    }
}

pub fn format_rate(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.5 {
        return "0 B/s".to_string();
    }
    format!("{}/s", format_bytes(bytes_per_sec.round() as u64))
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;

    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        format!("{rem_secs}s")
    }
}

pub fn short_device_id(id: &str) -> String {
    id.split('-').next().unwrap_or(id).chars().take(7).collect()
}

pub fn format_iso_timestamp(iso: &str) -> String {
    let trimmed = iso.trim();
    if trimmed.is_empty() || trimmed.starts_with("1970-01-01") || trimmed.starts_with("0001-01-01") {
        return "Nunca".to_string();
    }
    // Typical Syncthing RFC3339: "2026-12-08T12:45:10.123456-03:00" -> "2026-12-08 12:45:10"
    if let Some((date, rest)) = trimmed.split_once('T') {
        let time: String = rest.chars().take(8).collect();
        return format!("{date} {time}");
    }
    trimmed.to_string()
}

pub fn translate_folder_type(folder_type: &str) -> &'static str {
    match folder_type {
        "sendreceive" => "Enviar e Receber",
        "sendonly" => "Somente Enviar",
        "receiveonly" => "Somente Receber",
        "receiveencrypted" => "Receber Criptografado",
        _ => "Sincronização",
    }
}

/// Visual status tone:
/// 0 = ok (green), 1 = active/syncing (blue), 2 = paused/neutral (amber/gray), 3 = error (red)
pub fn translate_folder_state(state: &str, paused: bool, has_error: bool) -> (&'static str, i32) {
    if paused {
        return ("Pausada", 2);
    }
    if has_error || state == "error" {
        return ("Erro", 3);
    }
    match state {
        "idle" => ("Sincronizada", 0),
        "scanning" => ("Escaneando", 1),
        "scan-waiting" => ("Aguardando scan", 1),
        "sync-preparing" => ("Preparando sync", 1),
        "syncing" => ("Sincronizando", 1),
        "sync-waiting" => ("Aguardando sync", 1),
        "cleaning" => ("Limpando", 1),
        "clean-waiting" => ("Aguardando limpeza", 1),
        "" => ("Desconhecido", 2),
        _ => ("Ativa", 1),
    }
}

pub fn compute_progress_percent(global_bytes: u64, in_sync_bytes: u64, need_files: u64) -> f32 {
    if need_files == 0 && global_bytes == 0 {
        return 100.0;
    }
    if global_bytes == 0 {
        return 0.0;
    }
    let ratio = (in_sync_bytes as f64 / global_bytes as f64).clamp(0.0, 1.0);
    (ratio * 100.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_byte_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.00 KiB");
        assert_eq!(format_bytes(15 * 1024 * 1024), "15.0 MiB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GiB");
    }

    #[test]
    fn formats_rates_and_uptime() {
        assert_eq!(format_rate(0.0), "0 B/s");
        assert_eq!(format_rate(2048.0), "2.00 KiB/s");
        assert_eq!(format_uptime(45), "45s");
        assert_eq!(format_uptime(3665), "1h 1m");
        assert_eq!(format_uptime(90_000), "1d 1h");
    }

    #[test]
    fn computes_short_id_and_progress() {
        assert_eq!(short_device_id("ABCDEFG-1234567-HIJKLMN"), "ABCDEFG");
        assert_eq!(compute_progress_percent(1000, 500, 1), 50.0);
        assert_eq!(compute_progress_percent(0, 0, 0), 100.0);
    }
}
