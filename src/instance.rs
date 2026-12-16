use std::sync::Arc;

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

pub enum InstanceAcquisition {
    Primary(InstanceGuard),
    AlreadyRunning,
}

pub struct InstanceGuard {
    #[cfg(target_os = "linux")]
    socket_path: std::path::PathBuf,
    #[cfg(target_os = "windows")]
    lock_path: std::path::PathBuf,
    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    _marker: (),
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let _ = std::fs::remove_file(&self.socket_path);
        }
        #[cfg(target_os = "windows")]
        {
            let _ = std::fs::remove_file(&self.lock_path);
        }
    }
}

/// Attempts to acquire the single-instance lock.
/// If `wait_for_restart` is true (during self-update restart), waits briefly for the previous
/// instance to release its lock before falling back to waking it.
pub fn acquire_or_wake(on_wake: WakeCallback, wait_for_restart: bool) -> InstanceAcquisition {
    if wait_for_restart {
        for _ in 0..30 {
            if !is_other_instance_alive() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    #[cfg(target_os = "linux")]
    {
        linux::acquire_or_wake(on_wake)
    }
    #[cfg(target_os = "windows")]
    {
        windows::acquire_or_wake(on_wake)
    }
    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    {
        let _ = on_wake;
        InstanceAcquisition::Primary(InstanceGuard { _marker: () })
    }
}

fn is_other_instance_alive() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::is_alive()
    }
    #[cfg(target_os = "windows")]
    {
        windows::is_alive()
    }
    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{InstanceAcquisition, InstanceGuard, WakeCallback};
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::Duration;

    fn socket_path() -> PathBuf {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            if !runtime.trim().is_empty() {
                return PathBuf::from(runtime).join("syncthing-gui.sock");
            }
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        std::env::temp_dir().join(format!("syncthing-gui-{user}.sock"))
    }

    pub fn is_alive() -> bool {
        let path = socket_path();
        UnixStream::connect(&path).is_ok()
    }

    pub fn acquire_or_wake(on_wake: WakeCallback) -> InstanceAcquisition {
        let path = socket_path();

        if let Ok(mut stream) = UnixStream::connect(&path) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let _ = stream.write_all(b"SHOW\n");
            let _ = stream.flush();
            return InstanceAcquisition::AlreadyRunning;
        }

        // Remove stale socket left behind after an unclean exit
        let _ = std::fs::remove_file(&path);

        if let Ok(listener) = UnixListener::bind(&path) {
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut stream = stream;
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let mut buf = [0u8; 32];
                    if let Ok(n) = stream.read(&mut buf) {
                        if buf[..n].starts_with(b"SHOW") {
                            on_wake();
                        }
                    }
                }
            });
        }

        InstanceAcquisition::Primary(InstanceGuard { socket_path: path })
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{InstanceAcquisition, InstanceGuard, WakeCallback};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn lock_path() -> PathBuf {
        if let Some(dirs) = directories::ProjectDirs::from("", "", "syncthing-gui") {
            let _ = std::fs::create_dir_all(dirs.data_local_dir());
            return dirs.data_local_dir().join("instance.lock");
        }
        std::env::temp_dir().join("syncthing-gui-instance.lock")
    }

    pub fn is_alive() -> bool {
        let path = lock_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Some((port_str, _)) = content.trim().split_once(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    let addr = SocketAddr::from(([127, 0, 0, 1], port));
                    return TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok();
                }
            }
        }
        false
    }

    pub fn acquire_or_wake(on_wake: WakeCallback) -> InstanceAcquisition {
        let path = lock_path();

        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Some((port_str, token)) = content.trim().split_once(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    let addr = SocketAddr::from(([127, 0, 0, 1], port));
                    if let Ok(mut stream) =
                        TcpStream::connect_timeout(&addr, Duration::from_millis(300))
                    {
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                        let payload = format!("{token}:SHOW\n");
                        if stream.write_all(payload.as_bytes()).is_ok() {
                            let _ = stream.flush();
                            return InstanceAcquisition::AlreadyRunning;
                        }
                    }
                }
            }
        }

        if let Ok(listener) = TcpListener::bind("127.0.0.1:0") {
            if let Ok(addr) = listener.local_addr() {
                let nonce = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let token = format!("{}-{nonce}", std::process::id());
                let _ = std::fs::write(&path, format!("{}:{token}", addr.port()));

                let expected = format!("{token}:SHOW");
                std::thread::spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let mut stream = stream;
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut buf = [0u8; 128];
                        if let Ok(n) = stream.read(&mut buf) {
                            let msg = String::from_utf8_lossy(&buf[..n]);
                            if msg.trim() == expected {
                                on_wake();
                            }
                        }
                    }
                });
            }
        }

        InstanceAcquisition::Primary(InstanceGuard { lock_path: path })
    }
}
