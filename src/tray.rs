use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Offline,
    Synced,
    Syncing,
    Pending,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayState {
    pub status: TrayStatus,
    pub summary: String,
    pub connected: bool,
    pub all_paused: bool,
    pub service_available: bool,
    pub service_active: bool,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            status: TrayStatus::Offline,
            summary: "Syncthing · Offline".to_string(),
            connected: false,
            all_paused: false,
            service_available: false,
            service_active: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum TrayAction {
    ShowWindow,
    ToggleWindow,
    RescanAll,
    PauseAll,
    ResumeAll,
    OpenWebUi,
    StartService,
    QuitGuiOnly,
    QuitAndStopSyncthing,
}

pub type ActionCallback = Arc<dyn Fn(TrayAction) + Send + Sync>;

/// Renders a crisp 32x32 RGBA icon representing the current Syncthing status.
pub fn render_tray_icon_rgba(status: TrayStatus) -> Vec<u8> {
    const SIZE: usize = 32;
    let mut pixels = vec![0u8; SIZE * SIZE * 4];

    let accent: [u8; 3] = match status {
        TrayStatus::Synced => [61, 214, 140],   // green
        TrayStatus::Syncing => [91, 140, 255],  // blue
        TrayStatus::Pending => [240, 180, 76],  // amber
        TrayStatus::Error => [240, 100, 100],   // red
        TrayStatus::Offline => [130, 138, 156], // muted gray
    };
    let bg: [u8; 3] = [20, 25, 37];
    let white: [u8; 3] = [237, 240, 247];

    let center = (SIZE as f32 - 1.0) * 0.5;
    let outer_r = 14.5_f32;
    let ring_inner_r = 11.4_f32;

    // Nodes inside the circle (Syncthing-inspired triad)
    let p_mid = (16.5_f32, 16.5_f32);
    let p_tr = (23.2_f32, 11.6_f32);
    let p_bl = (8.8_f32, 18.6_f32);
    let p_br = (19.6_f32, 24.0_f32);

    let segments = [(p_mid, p_tr), (p_mid, p_bl), (p_mid, p_br)];
    let nodes = [
        (p_mid, 2.5_f32, accent),
        (p_tr, 2.2_f32, white),
        (p_bl, 2.2_f32, white),
        (p_br, 2.1_f32, white),
    ];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32;
            let fy = y as f32;
            let dist = ((fx - center).powi(2) + (fy - center).powi(2)).sqrt();

            let mut out = [0.0_f32; 4];

            // Outer circular badge
            let badge_alpha = (outer_r + 0.7 - dist).clamp(0.0, 1.0);
            if badge_alpha > 0.0 {
                // Blend dark background + colored ring
                let ring_t = ((dist - ring_inner_r) / 1.1).clamp(0.0, 1.0);
                let r = bg[0] as f32 * (1.0 - ring_t) + accent[0] as f32 * ring_t;
                let g = bg[1] as f32 * (1.0 - ring_t) + accent[1] as f32 * ring_t;
                let b = bg[2] as f32 * (1.0 - ring_t) + accent[2] as f32 * ring_t;
                out = [r, g, b, badge_alpha];

                // Connecting lines
                let mut line_alpha = 0.0_f32;
                for &(a, b_pt) in &segments {
                    let d = point_segment_dist(fx, fy, a, b_pt);
                    line_alpha = line_alpha.max((1.35 - d).clamp(0.0, 1.0));
                }
                if line_alpha > 0.0 {
                    out = alpha_over(out, [white[0] as f32, white[1] as f32, white[2] as f32, line_alpha]);
                }

                // Nodes
                for &(pt, radius, col) in &nodes {
                    let d = ((fx - pt.0).powi(2) + (fy - pt.1).powi(2)).sqrt();
                    let na = (radius + 0.6 - d).clamp(0.0, 1.0);
                    if na > 0.0 {
                        out = alpha_over(out, [col[0] as f32, col[1] as f32, col[2] as f32, na]);
                    }
                }
            }

            let idx = (y * SIZE + x) * 4;
            pixels[idx] = out[0].round().clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = out[1].round().clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = out[2].round().clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = (out[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    pixels
}

#[cfg(target_os = "linux")]
fn rgba_to_argb32(rgba: &[u8]) -> Vec<u8> {
    let mut argb = Vec::with_capacity(rgba.len());
    for chunk in rgba.as_chunks::<4>().0 {
        argb.push(chunk[3]); // A
        argb.push(chunk[0]); // R
        argb.push(chunk[1]); // G
        argb.push(chunk[2]); // B
    }
    argb
}

fn alpha_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3];
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0001 {
        return [0.0; 4];
    }
    let r = (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a;
    let g = (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a;
    let b = (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a;
    [r, g, b, out_a]
}

fn point_segment_dist(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 0.0001 {
        return ((px - a.0).powi(2) + (py - a.1).powi(2)).sqrt();
    }
    let t = (((px - a.0) * dx + (py - a.1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a.0 + t * dx;
    let proj_y = a.1 + t * dy;
    ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
}

pub struct TrayController {
    #[cfg(target_os = "linux")]
    inner: Option<linux::LinuxTrayController>,
    #[cfg(target_os = "windows")]
    inner: Option<windows::WindowsTrayController>,
    #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
    _marker: (),
}

impl TrayController {
    pub fn spawn(on_action: ActionCallback) -> Self {
        #[cfg(target_os = "linux")]
        {
            Self {
                inner: linux::LinuxTrayController::spawn(on_action),
            }
        }
        #[cfg(target_os = "windows")]
        {
            Self {
                inner: windows::WindowsTrayController::spawn(on_action),
            }
        }
        #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
        {
            let _ = on_action;
            Self { _marker: () }
        }
    }

    pub fn is_active(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            self.inner.is_some()
        }
        #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
        {
            false
        }
    }

    pub fn update(&self, state: TrayState) {
        #[cfg(target_os = "linux")]
        if let Some(ctrl) = &self.inner {
            ctrl.update(state);
        }
        #[cfg(target_os = "windows")]
        if let Some(ctrl) = &self.inner {
            ctrl.update(state);
        }
        #[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
        let _ = state;
    }

    pub fn shutdown(&self) {
        #[cfg(target_os = "linux")]
        if let Some(ctrl) = &self.inner {
            ctrl.shutdown();
        }
        #[cfg(target_os = "windows")]
        if let Some(ctrl) = &self.inner {
            ctrl.shutdown();
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{render_tray_icon_rgba, rgba_to_argb32, ActionCallback, TrayAction, TrayState};
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::{MenuItem, StandardItem};
    use std::sync::Mutex;

    struct SyncthingTray {
        state: TrayState,
        on_action: ActionCallback,
    }

    impl ksni::Tray for SyncthingTray {
        fn id(&self) -> String {
            "syncthing-gui".to_string()
        }

        fn title(&self) -> String {
            "Syncthing GUI".to_string()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let rgba = render_tray_icon_rgba(self.state.status);
            vec![ksni::Icon {
                width: 32,
                height: 32,
                data: rgba_to_argb32(&rgba),
            }]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Syncthing GUI".to_string(),
                description: self.state.summary.clone(),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            (self.on_action)(TrayAction::ToggleWindow);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let mut items: Vec<MenuItem<Self>> = vec![
                StandardItem {
                    label: self.state.summary.clone(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Abrir Syncthing GUI".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        (this.on_action)(TrayAction::ShowWindow);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Escanear todas as pastas".to_string(),
                    enabled: self.state.connected,
                    activate: Box::new(|this: &mut Self| {
                        (this.on_action)(TrayAction::RescanAll);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if self.state.all_paused {
                        "Retomar todos os dispositivos".to_string()
                    } else {
                        "Pausar todos os dispositivos".to_string()
                    },
                    enabled: self.state.connected,
                    activate: Box::new(|this: &mut Self| {
                        if this.state.all_paused {
                            (this.on_action)(TrayAction::ResumeAll);
                        } else {
                            (this.on_action)(TrayAction::PauseAll);
                        }
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Abrir Web UI".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        (this.on_action)(TrayAction::OpenWebUi);
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
            ];

            if !self.state.connected && self.state.service_available && !self.state.service_active {
                items.push(
                    StandardItem {
                        label: "Iniciar Syncthing (systemd)".to_string(),
                        activate: Box::new(|this: &mut Self| {
                            (this.on_action)(TrayAction::StartService);
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }

            items.push(
                StandardItem {
                    label: "Fechar somente a GUI".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        (this.on_action)(TrayAction::QuitGuiOnly);
                    }),
                    ..Default::default()
                }
                .into(),
            );

            if self.state.connected || self.state.service_active {
                items.push(
                    StandardItem {
                        label: if self.state.service_available && self.state.service_active {
                            "Fechar e desligar systemd".to_string()
                        } else {
                            "Fechar e desligar Syncthing".to_string()
                        },
                        activate: Box::new(|this: &mut Self| {
                            (this.on_action)(TrayAction::QuitAndStopSyncthing);
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }

            items
        }
    }

    pub struct LinuxTrayController {
        handle: Handle<SyncthingTray>,
        last_state: Mutex<TrayState>,
    }

    impl LinuxTrayController {
        pub fn spawn(on_action: ActionCallback) -> Option<Self> {
            let initial = TrayState::default();
            let tray = SyncthingTray {
                state: initial.clone(),
                on_action,
            };
            let handle = tray.spawn().ok()?;
            Some(Self {
                handle,
                last_state: Mutex::new(initial),
            })
        }

        pub fn update(&self, state: TrayState) {
            if let Ok(mut guard) = self.last_state.lock() {
                if *guard == state {
                    return;
                }
                *guard = state.clone();
            }
            self.handle.update(|tray| {
                tray.state = state;
            });
        }

        pub fn shutdown(&self) {
            self.handle.shutdown();
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{render_tray_icon_rgba, ActionCallback, TrayAction, TrayState};
    use std::cell::RefCell;
    use std::sync::Mutex;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    thread_local! {
        static WIN_TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    }

    pub struct WindowsTrayController {
        last_state: Mutex<TrayState>,
    }

    impl WindowsTrayController {
        pub fn spawn(on_action: ActionCallback) -> Option<Self> {
            let menu = Menu::new();
            let item_open = MenuItem::new("Abrir Syncthing GUI", true, None);
            let item_rescan = MenuItem::new("Escanear todas as pastas", true, None);
            let item_webui = MenuItem::new("Abrir Web UI", true, None);
            let item_quit = MenuItem::new("Fechar somente a GUI", true, None);
            let item_stop = MenuItem::new("Fechar e desligar Syncthing", true, None);

            let _ = menu.append(&item_open);
            let _ = menu.append(&item_rescan);
            let _ = menu.append(&item_webui);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_quit);
            let _ = menu.append(&item_stop);

            let id_open = item_open.id().clone();
            let id_rescan = item_rescan.id().clone();
            let id_webui = item_webui.id().clone();
            let id_quit = item_quit.id().clone();
            let id_stop = item_stop.id().clone();

            let initial = TrayState::default();
            let rgba = render_tray_icon_rgba(initial.status);
            let icon = Icon::from_rgba(rgba, 32, 32).ok()?;

            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip(&initial.summary)
                .with_icon(icon)
                .build()
                .ok()?;

            WIN_TRAY.with(|cell| {
                *cell.borrow_mut() = Some(tray);
            });

            let cb_menu = on_action.clone();
            std::thread::spawn(move || {
                while let Ok(event) = MenuEvent::receiver().recv() {
                    if event.id == id_open {
                        cb_menu(TrayAction::ShowWindow);
                    } else if event.id == id_rescan {
                        cb_menu(TrayAction::RescanAll);
                    } else if event.id == id_webui {
                        cb_menu(TrayAction::OpenWebUi);
                    } else if event.id == id_quit {
                        cb_menu(TrayAction::QuitGuiOnly);
                    } else if event.id == id_stop {
                        cb_menu(TrayAction::QuitAndStopSyncthing);
                    }
                }
            });

            let cb_click = on_action;
            std::thread::spawn(move || {
                while let Ok(event) = TrayIconEvent::receiver().recv() {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        cb_click(TrayAction::ToggleWindow);
                    }
                }
            });

            Some(Self {
                last_state: Mutex::new(initial),
            })
        }

        pub fn update(&self, state: TrayState) {
            if let Ok(mut guard) = self.last_state.lock() {
                if *guard == state {
                    return;
                }
                *guard = state.clone();
            }
            let _ = slint::invoke_from_event_loop(move || {
                WIN_TRAY.with(|cell| {
                    if let Some(tray) = cell.borrow().as_ref() {
                        let _ = tray.set_tooltip(Some(&state.summary));
                        let rgba = render_tray_icon_rgba(state.status);
                        if let Ok(icon) = Icon::from_rgba(rgba, 32, 32) {
                            let _ = tray.set_icon(Some(icon));
                        }
                    }
                });
            });
        }

        pub fn shutdown(&self) {
            WIN_TRAY.with(|cell| {
                *cell.borrow_mut() = None;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_32x32_rgba_icon() {
        let rgba = render_tray_icon_rgba(TrayStatus::Synced);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // Center pixel should be opaque
        let center_alpha = rgba[(16 * 32 + 16) * 4 + 3];
        assert!(center_alpha > 200);
        // Corner pixel should be transparent
        assert_eq!(rgba[3], 0);
    }
}
