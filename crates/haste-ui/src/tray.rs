//! The tray keeps the same app icon; the tooltip and menu report activity.

use crate::icons::tray_icon;
use rune::{Tray, TrayEvent, TrayItem, TraySpec};
use std::sync::{Arc, Mutex};

pub struct TrayCallbacks {
    pub on_open_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_open_history: Arc<dyn Fn() + Send + Sync>,
    pub on_toggle_pin: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_quit: Arc<dyn Fn() + Send + Sync>,
}

pub struct TrayController {
    state: Option<Mutex<TrayState>>,
}

struct TrayState {
    tray: Tray,
    pinned: bool,
    status: String,
}

impl TrayState {
    fn refresh_menu(&self) {
        self.tray.set_menu(build_menu(&self.status, self.pinned));
    }
}

impl TrayController {
    pub fn install(initial_pinned: bool, callbacks: TrayCallbacks) -> Self {
        let spec = TraySpec::new("dev.haste.app", "Haste", tray_icon())
            .tooltip("Haste: hold the hotkey to speak")
            .menu(build_menu("Idle", initial_pinned));

        let state = match Tray::new(spec, move |event| match event {
            TrayEvent::Activate { .. } => (callbacks.on_open_settings)(),
            TrayEvent::Menu(id) => match id.as_str() {
                "settings" => (callbacks.on_open_settings)(),
                "history" => (callbacks.on_open_history)(),
                "pin" => (callbacks.on_toggle_pin)(true),
                "unpin" => (callbacks.on_toggle_pin)(false),
                "quit" => (callbacks.on_quit)(),
                _ => {}
            },
            _ => {}
        }) {
            Ok(tray) => Some(Mutex::new(TrayState {
                tray,
                pinned: initial_pinned,
                status: "Idle".into(),
            })),
            Err(e) => {
                eprintln!("haste: tray unavailable: {e}");
                None
            }
        };
        Self { state }
    }

    pub fn set_status(&self, status_text: &str) {
        let Some(state) = &self.state else { return };
        let mut state = state.lock().unwrap();
        if state.status != status_text {
            status_text.clone_into(&mut state.status);
            state.tray.set_tooltip(format!("Haste: {status_text}"));
            #[cfg(target_os = "macos")]
            state
                .tray
                .set_accessibility_label(format!("Haste: {status_text}"));
            state.refresh_menu();
        }
    }

    pub fn set_pinned(&self, pinned: bool) {
        let Some(state) = &self.state else { return };
        let mut state = state.lock().unwrap();
        if state.pinned != pinned {
            state.pinned = pinned;
            state.refresh_menu();
        }
    }
}

fn build_menu(status: &str, pinned: bool) -> Vec<TrayItem> {
    // The action belongs to the checkbox the user saw, even if settings change
    // while the native menu is open. The app publishes the result via set_pinned.
    let pin_action = if pinned { "unpin" } else { "pin" };
    vec![
        TrayItem::action("status", format!("Haste: {status}")).enabled(false),
        TrayItem::Separator,
        TrayItem::action("settings", "Open Settings…"),
        TrayItem::action("history", "History & Artifacts"),
        TrayItem::check(pin_action, "Always show pill", pinned),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Haste"),
    ]
}
