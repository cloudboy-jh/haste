//! Rune owns the platform icon. The popover reads the same state as the companion;
//! all mutations go through the desktop's normal settings and session paths.
pub(crate) mod panel;
#[cfg(windows)]
pub(crate) mod windows;

use crate::pill::Permission;
use crate::settings::{SettingsState, Tab, UiAction};
use panel::{Panel, SIZE};
use rune::{
    App, AppHandle, DisplayTarget, KeyEvent, KeyPolicy, OverlayHandle, OverlayInput,
    OverlayOptions, OverlayPlacement, OverlaySpec, Tray, TrayEvent, TraySpec, Tx,
};
use std::sync::Arc;

pub(crate) struct DesktopLink {
    pub(crate) app: AppHandle<SettingsState>,
    tray: Option<Tray>,
    panel: OverlayHandle<Panel>,
    open: bool,
    status: Option<Status>,
    #[cfg(windows)]
    dark: bool,
    #[cfg(windows)]
    pub(crate) microphone_denied: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Status {
    voice: &'static str,
    running: usize,
    paused: usize,
    approvals: usize,
    repair: Option<Permission>,
}

impl Status {
    fn read(s: &SettingsState) -> Self {
        let mut status = Self {
            voice: s.voice_status(),
            repair: s.permission_needed(),
            ..Default::default()
        };
        for task in &s.tasks {
            if task.approval.is_some() {
                status.approvals += 1;
            } else if task.paused {
                status.paused += 1;
            } else {
                status.running += 1;
            }
        }
        status
    }

    fn label(self) -> String {
        let mut label = self.voice.to_owned();
        if self.approvals > 0 && self.voice != "Approval needed" {
            label.push_str(" · Approval needed");
        } else if self.running > 0 {
            label.push_str(&format!(" · {} running", self.running));
        } else if self.paused > 0 {
            label.push_str(&format!(" · {} paused", self.paused));
        }
        label
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Close,
    Open(Tab),
    Microphone(Option<String>),
    Isolation,
    Pin,
    Pause,
    Repair(Permission),
    Quit,
}

impl SettingsState {
    pub(crate) fn open_desktop(&mut self, page: Tab) {
        self.hide_tray();
        #[cfg(target_os = "macos")]
        {
            self.workspace.visible = self.desktop.is_some();
        }
        self.navigate(page);
        if let Some(link) = &self.desktop {
            link.app.set_dock_icon(true);
            link.app.open();
        }
    }

    pub(crate) fn sync_tray(&mut self) {
        let status = Status::read(self);
        let Some(link) = &mut self.desktop else {
            return;
        };
        if link.status != Some(status) {
            link.status = Some(status);
            if let Some(tray) = &link.tray {
                let tip = format!("{}: {}", app_label!(""), status.label());
                tray.set_accessibility_label(&tip);
                tray.set_tooltip(tip);
            }
        }
        if link.open {
            let panel = link.panel.clone();
            let data = panel::Data::read(self, status);
            panel.update(move |p, _| p.data = data);
        }
    }

    pub(crate) fn hide_tray(&mut self) {
        if let Some(link) = &mut self.desktop {
            if !link.open {
                return;
            }
            link.open = false;
            if let Some(tray) = &link.tray {
                tray.set_highlighted(false);
            }
            link.panel.update(|p, _| p.close());
            link.panel.hide();
        }
    }

    pub(crate) fn toggle_tray(&mut self) {
        let Some(link) = &mut self.desktop else {
            return;
        };
        if link.open {
            self.hide_tray();
            return;
        }
        let Some(tray) = &link.tray else { return };
        let rect = tray.rect();
        let point = rect
            .map(|[x, y, w, h]| (x + w / 2, y + h / 2))
            .or_else(crate::pill::pointer_position);
        let displays = rune::displays();
        let handle = link.panel.clone();
        if let Some(d) = point
            .and_then(|p| crate::pill::display_at(&displays, p))
            .or_else(|| displays.iter().find(|d| d.primary))
        {
            handle.set_display(
                d.id.clone()
                    .map(DisplayTarget::Id)
                    .unwrap_or(DisplayTarget::Primary),
            );
            let ((x, y), (w, h)) = d.work_area();
            let scale = d.scale as f32;
            let (px, py) = point.unwrap_or((x + w as i32, y));
            let (left, top) = position(
                (w as f32 / scale, h as f32 / scale),
                ((px - x) as f32 / scale, (py - y) as f32 / scale),
            );
            handle.set_placement(Some(OverlayPlacement::Rect {
                x: left + (x - d.position.0) as f32 / scale,
                y: top + (y - d.position.1) as f32 / scale,
                width: SIZE.0,
                height: SIZE.1,
            }));
        }
        link.open = true;
        tray.set_highlighted(true);
        #[cfg(any(windows, target_os = "macos"))]
        {
            let watch = crate::pill::watch_dismissal(&handle, rect, Panel::dismiss);
            handle.update(move |p, _| p.watch = Some(watch));
        }
        self.sync_tray();
        handle.show();
        if !self.preview {
            self.emit(UiAction::RefreshMicrophones);
        }
    }

    pub(crate) fn review_access(&self, permission: Permission) {
        // An older popover must never prompt for a different grant.
        if self.permission_needed() != Some(permission) {
            return;
        }
        #[cfg(target_os = "macos")]
        haste_core::platform::macos::request_permission(match permission {
            Permission::Microphone => "microphone",
            Permission::Accessibility => "accessibility",
        });
        #[cfg(windows)]
        windows::open_microphone_settings();
    }

    fn tray_action(&mut self, action: Action) {
        match action {
            Action::Close => self.hide_tray(),
            Action::Open(tab) => self.open_desktop(tab),
            Action::Quit => {
                if let Some(link) = &self.desktop {
                    link.app.quit();
                }
            }
            Action::Repair(permission) => {
                self.hide_tray();
                self.review_access(permission);
            }
            Action::Pause => self.pause_voice(!self.paused),
            Action::Microphone(name) => {
                self.settings.microphone = name;
                self.save();
            }
            Action::Isolation => {
                self.settings.voice_isolation ^= true;
                self.save();
            }
            Action::Pin => {
                self.settings.pill.pinned ^= true;
                self.save();
            }
        }
    }
}

// Coordinates are points relative to the work area, not global physical
// pixels. Keep the popover inside it, including on side-mounted taskbars.
fn position((w, h): (f32, f32), (x, y): (f32, f32)) -> (f32, f32) {
    let inset = 6.0;
    let fit = |at: f32, span: f32| at.clamp(inset, (span - inset).max(inset));
    let left = fit(x - SIZE.0 * 0.5, w - SIZE.0);
    let top = if x <= 0.0 || x >= w {
        y - SIZE.1 * 0.5
    } else if y < h * 0.5 {
        y + 18.0
    } else {
        y - 18.0 - SIZE.1
    };
    (left, fit(top, h - SIZE.1))
}

pub(crate) fn desktop_key(s: &mut SettingsState, event: &KeyEvent, _: &mut Tx) -> bool {
    if s.recording_shortcut() || event.mods.shift || event.mods.alt {
        return false;
    }
    #[cfg(target_os = "macos")]
    if event.key == rune::Key::Escape && crate::settings::home::dismiss(s) {
        return true;
    }
    if event.is_command(',') {
        s.navigate(Tab::General);
    } else if let Some(link) = &s.desktop {
        if event.is_command('w') {
            link.app.close();
        } else if event.is_command('q') {
            link.app.quit();
        } else {
            return false;
        }
    } else {
        return false;
    }
    true
}

pub(crate) fn install(app: &mut App<SettingsState>) {
    let desktop = app.handle();
    let target = desktop.clone();
    let state = Panel::new(Arc::new(move |action| {
        target.update(move |s, _| s.tray_action(action))
    }));
    let spec = OverlaySpec::new("haste-tray", SIZE, panel::view)
        .options(OverlayOptions {
            input: OverlayInput::All,
            keys: KeyPolicy::OnDemand,
            ..Default::default()
        })
        .on_key(Panel::key)
        .srgb_blend(true);
    let panel = app.overlay(spec, state);
    #[cfg(windows)]
    let dark = windows::dark_taskbar();
    #[cfg(not(windows))]
    let dark = true;
    let name = app_label!("");
    let icon = TraySpec::new("dev.haste.app", name, crate::icons::tray_icon(dark)).tooltip(name);
    let target = desktop.clone();
    let tray = Tray::new(icon, move |event| {
        if matches!(event, TrayEvent::Activate { .. } | TrayEvent::MenuOpened) {
            target.update(|s, _| s.toggle_tray());
        }
    })
    .map_err(|error| eprintln!("Haste: could not create tray icon: {error:?}"))
    .ok();
    let link = DesktopLink {
        app: desktop.clone(),
        tray,
        panel,
        open: false,
        status: None,
        #[cfg(windows)]
        dark,
        #[cfg(windows)]
        microphone_denied: false,
    };
    desktop.update(move |s, _| {
        let missing = link.tray.is_none();
        s.desktop = Some(link);
        if missing {
            s.open_desktop(Tab::Home);
        }
        s.sync_tray();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_changes_only_the_selected_preferences_and_pause_is_temporary() {
        use crate::settings::UiActions;
        use rune::{Env, Runtime};
        let (tx, actions) = std::sync::mpsc::channel();
        let (send, events) = std::sync::mpsc::channel();
        let mut desktop = SettingsState::new(
            Default::default(),
            vec![],
            UiActions {
                dispatch: Arc::new(move |event| send.send(event).unwrap()),
            },
        );
        desktop.settings.microphone = Some("USB".into());
        desktop.settings.voice_isolation = true;
        desktop.settings.pill.pinned = false;
        desktop.microphones = vec!["USB".into(), "Studio".into()];
        let mut panel = Panel::new(Arc::new(move |action| tx.send(action).unwrap()));
        panel.data = panel::Data::read(&desktop, Status::read(&desktop));
        let mut rt = Runtime::with_text(
            panel,
            panel::view,
            SIZE,
            Env::new(false, 1.25),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("Microphone");
        rt.click("Studio");
        desktop.tray_action(actions.try_recv().unwrap());
        rt.click("Voice Isolation");
        desktop.tray_action(actions.try_recv().unwrap());
        rt.click("Always show pill");
        desktop.tray_action(actions.try_recv().unwrap());
        rt.click(app_label!("Pause "));
        desktop.tray_action(actions.try_recv().unwrap());
        for (isolation, pinned) in [(true, false), (false, false), (false, true)] {
            let UiAction::SaveSettings(settings) = events.try_recv().unwrap() else {
                panic!()
            };
            assert_eq!(settings.microphone.as_deref(), Some("Studio"));
            assert_eq!(
                (settings.voice_isolation, settings.pill.pinned),
                (isolation, pinned)
            );
        }
        assert!(matches!(events.try_recv(), Ok(UiAction::PauseVoice(true))));
        assert_eq!(desktop.voice_status(), "Paused");
        rt.state.data = panel::Data::read(&desktop, Status::read(&desktop));
        rt.frame(0.0);
        rt.click(app_label!("Resume "));
        desktop.tray_action(actions.try_recv().unwrap());
        assert!(matches!(events.try_recv(), Ok(UiAction::PauseVoice(false))));
        rt.click(if cfg!(target_os = "macos") {
            "History"
        } else {
            "Recent activity"
        });
        desktop.tray_action(actions.try_recv().unwrap());
        assert_eq!(desktop.tab, Tab::History);
        assert!(matches!(
            events.try_recv(),
            Ok(UiAction::RefreshHistory { traces: true })
        ));
        rt.click("Settings");
        desktop.tray_action(actions.try_recv().unwrap());
        assert_eq!(desktop.tab, Tab::General);
        rt.click(app_label!("Open "));
        desktop.tray_action(actions.try_recv().unwrap());
        assert_eq!(desktop.tab, Tab::Home);
    }

    #[test]
    fn tray_stays_inside_the_work_area_at_each_edge() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (w, h) = (1920.0 / scale, 1080.0 / scale);
            for point in [
                (w - 12.0, -11.0),
                (w - 12.0, h + 16.0),
                (-16.0, h / 2.0),
                (w + 16.0, h / 2.0),
            ] {
                let (x, y) = position((w, h), point);
                assert!(x >= 0.0 && x + SIZE.0 <= w && y >= 0.0 && y + SIZE.1 <= h);
                if point.1 < 0.0 {
                    assert!(y < 12.0);
                }
                if point.1 > h {
                    assert!(y + SIZE.1 > h - 12.0);
                }
                if point.0 < 0.0 {
                    assert!(x < 12.0);
                }
                if point.0 > w {
                    assert!(x + SIZE.0 > w - 12.0);
                }
            }
        }
    }
}
