//! System tray icon & menu (`assets/tray/hare-active` when active,
//! monochrome pearl hare when idle).

use crate::icons::{tray_icon_active, tray_icon_idle};
use rune::{Tray, TrayEvent, TrayItem, TraySpec};
use std::sync::{Arc, Mutex};

pub struct TrayCallbacks {
    pub on_open_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_open_history: Arc<dyn Fn() + Send + Sync>,
    pub on_toggle_pin: Arc<dyn Fn() -> bool + Send + Sync>,
    pub on_demo_cycle: Arc<dyn Fn() + Send + Sync>,
    pub on_quit: Arc<dyn Fn() + Send + Sync>,
}

pub struct TrayController {
    tray: Arc<Mutex<Option<Tray>>>,
    pinned: Arc<Mutex<bool>>,
    status: Arc<Mutex<String>>,
}

impl TrayController {
    pub fn install(initial_pinned: bool, callbacks: TrayCallbacks) -> Self {
        let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));
        let pinned_slot = Arc::new(Mutex::new(initial_pinned));
        let status_slot = Arc::new(Mutex::new("Idle".to_string()));

        let spec = TraySpec::new("dev.haste.app", "Haste", tray_icon_idle())
            .tooltip("Haste — hold hotkey to speak")
            .menu(build_menu("Idle", initial_pinned));

        let tray_for_cb = tray_slot.clone();
        let pinned_for_cb = pinned_slot.clone();
        let status_for_cb = status_slot.clone();
        match Tray::new(spec, move |event| match event {
            TrayEvent::Activate { .. } => (callbacks.on_open_settings)(),
            TrayEvent::Menu(id) => match id.as_str() {
                "settings" => (callbacks.on_open_settings)(),
                "history" => (callbacks.on_open_history)(),
                "pin" => {
                    let next = (callbacks.on_toggle_pin)();
                    *pinned_for_cb.lock().unwrap() = next;
                    let st = status_for_cb.lock().unwrap().clone();
                    if let Some(t) = tray_for_cb.lock().unwrap().as_ref() {
                        t.set_menu(build_menu(&st, next));
                    }
                }
                "demo" => (callbacks.on_demo_cycle)(),
                "quit" => (callbacks.on_quit)(),
                _ => {}
            },
            _ => {}
        }) {
            Ok(t) => *tray_slot.lock().unwrap() = Some(t),
            Err(e) => eprintln!("haste: tray unavailable: {e}"),
        }

        Self {
            tray: tray_slot,
            pinned: pinned_slot,
            status: status_slot,
        }
    }

    pub fn set_active(&self, active: bool, status_text: &str) {
        *self.status.lock().unwrap() = status_text.to_string();
        let pinned = *self.pinned.lock().unwrap();
        if let Some(t) = self.tray.lock().unwrap().as_ref() {
            let icon = if active {
                tray_icon_active()
            } else {
                tray_icon_idle()
            };
            let _ = t.set_icon(icon);
            t.set_tooltip(format!("Haste — {status_text}"));
            t.set_menu(build_menu(status_text, pinned));
        }
    }

    pub fn set_pinned(&self, pinned: bool) {
        *self.pinned.lock().unwrap() = pinned;
        let st = self.status.lock().unwrap().clone();
        if let Some(t) = self.tray.lock().unwrap().as_ref() {
            t.set_menu(build_menu(&st, pinned));
        }
    }
}

fn build_menu(status: &str, pinned: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("settings", format!("Haste — {status}")),
        TrayItem::Separator,
        TrayItem::action("settings", "Open Settings…"),
        TrayItem::action("history", "History & Artifacts"),
        TrayItem::check("pin", "Pin Floating Pill", pinned),
        TrayItem::Separator,
        TrayItem::action("demo", "Preview Pill States"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Haste"),
    ]
}
