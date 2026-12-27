use super::{Action, Permission, SettingsState, Status, Tab};
use crate::settings::controls::{Paint, HAND, HISTORY, MIC, NEXT, PIN, POWER, SLIDERS, SPEECH};
use rune::{
    col, el, icon, row, spacer, text, Cx, El, Icon, Key, KeyEvent, Pixels, ScrollSpec, TextStyle,
    Tx,
};
use rune_kit::Switch;
use std::sync::Arc;

pub(crate) const SIZE: (f32, f32) = (
    318.0,
    if cfg!(target_os = "macos") {
        392.0
    } else {
        356.0
    },
);

#[derive(Default)]
pub(super) struct Data {
    status: Status,
    theme: haste_core::storage::Theme,
    microphone: Option<String>,
    devices: Vec<String>,
    isolation: bool,
    pinned: bool,
    paused: bool,
}

impl Data {
    pub(super) fn read(s: &SettingsState, status: Status) -> Self {
        Self {
            status,
            theme: s.settings.theme,
            microphone: s.settings.microphone.clone(),
            devices: s.microphones.clone(),
            isolation: s.settings.voice_isolation,
            pinned: s.settings.pill.pinned,
            paused: s.paused,
        }
    }
}

pub(crate) struct Panel {
    pub(super) data: Data,
    dispatch: Arc<dyn Fn(Action) + Send + Sync>,
    icon: Pixels,
    picking: bool,
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) watch: Option<Arc<()>>,
}

impl Panel {
    pub(super) fn new(dispatch: Arc<dyn Fn(Action) + Send + Sync>) -> Self {
        Self {
            data: Data::default(),
            dispatch,
            icon: crate::icons::app_icon_pixels(),
            picking: false,
            #[cfg(any(windows, target_os = "macos"))]
            watch: None,
        }
    }

    pub(crate) fn snapshot(picking: bool) -> Self {
        let mut panel = Self::new(Arc::new(|_| unreachable!("snapshots are read-only")));
        panel.data = Data {
            status: Status {
                voice: "Ready",
                running: 2,
                ..Default::default()
            },
            theme: Default::default(),
            microphone: Some("Studio Display Microphone".into()),
            devices: vec![
                "Built-in Microphone".into(),
                "Studio Display Microphone".into(),
            ],
            isolation: true,
            pinned: false,
            paused: false,
        };
        panel.picking = picking;
        panel
    }

    pub(super) fn close(&mut self) {
        self.picking = false;
        #[cfg(any(windows, target_os = "macos"))]
        {
            self.watch = None;
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn dismiss(&mut self, click: Option<(f32, f32)>) -> bool {
        if click.is_some_and(|(x, y)| (0.0..SIZE.0).contains(&x) && (0.0..SIZE.1).contains(&y)) {
            return false;
        }
        (self.dispatch)(Action::Close);
        false
    }

    pub(super) fn key(&mut self, event: &KeyEvent, _: &mut Tx) -> bool {
        if event.mods.shift || event.mods.alt {
            return false;
        }
        let action = if event.key == Key::Escape || event.is_command('w') {
            Action::Close
        } else if event.is_command(',') {
            Action::Open(Tab::General)
        } else if event.is_command('q') {
            Action::Quit
        } else {
            return false;
        };
        (self.dispatch)(action);
        true
    }
}

fn button(p: Paint, name: &str) -> El {
    row()
        .key(name)
        .label(name)
        .role("button")
        .focusable(true)
        .focus_ring(1.5, -1.0, p.k.c.border_focus)
        .radius(8.0)
        .hover(p.k.c.hover)
        .press(p.k.c.pressed)
        .center_y()
        .h(36.0)
        .gap(10.0)
        .px(10.0)
}

fn item(p: Paint, glyph: &'static Icon, title: &str) -> El {
    button(p, title)
        .child(icon(glyph, 16.0).color(p.k.c.icon_base).a11y_hidden())
        .child(text(title).font(p.k.ty.ui).color(p.k.c.text_base))
        .child(spacer())
}

fn toggle(p: Paint, glyph: &'static Icon, title: &str, on: bool, action: Action) -> El {
    item(p, glyph, title)
        .role("switch")
        .checked(on)
        .child(Switch::new(on).build(p.k).focusable(false).a11y_hidden())
        .on_press(move |s: &mut Panel, _: &mut Tx| (s.dispatch)(action.clone()))
}

fn divider(p: Paint) -> El {
    row()
        .h(9.0)
        .center_y()
        .px(10.0)
        .child(el().w_full().h(p.hair).fill(p.k.c.border_muted))
}

fn picker(p: Paint, data: &Data) -> El {
    let k = p.k;
    let mut list = col().key("inputs").grow(1.0).min_h(0.0).scroll(ScrollSpec {
        stick_bottom: false,
    });
    for device in std::iter::once(None).chain(data.devices.iter().map(Some)) {
        let name = device.map_or("Automatic", String::as_str);
        let selected = device == data.microphone.as_ref();
        let choice = device.cloned();
        list = list.child(
            button(p, name)
                .role("radio")
                .checked(selected)
                .child(el().size(7.0, 7.0).radius(4.0).fill(if selected {
                    k.c.bg_accent
                } else {
                    k.c.border_muted
                }))
                .child(
                    text(name)
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .min_w(0.0)
                        .truncate(),
                )
                .on_press(move |s: &mut Panel, _: &mut Tx| {
                    s.picking = false;
                    (s.dispatch)(Action::Microphone(choice.clone()));
                }),
        );
    }
    col()
        .h_full()
        .child(
            button(p, "Back")
                .child(
                    text("‹  Microphone")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base),
                )
                .on_press(|s: &mut Panel, _: &mut Tx| s.picking = false),
        )
        .child(divider(p))
        .child(list)
        .child(divider(p))
        .child(
            item(p, &SLIDERS, "Microphone settings")
                .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Open(Tab::Voice))),
        )
}

pub(crate) fn view(s: &Panel, cx: &mut Cx<Panel>) -> El {
    let p = Paint::new(cx.env(), s.data.theme);
    let k = p.k;
    let data = &s.data;
    let shell = col()
        .w_full()
        .h_full()
        .radius(16.0)
        .fill(k.c.bg_base)
        .border(p.hair, k.c.border_base)
        .px(9.0)
        .py(9.0);
    if s.picking {
        return shell.child(picker(p, data));
    }
    let repair = data.status.repair;
    let color = if data.paused {
        k.c.text_muted
    } else if repair == Some(Permission::Microphone) {
        k.c.danger.fg
    } else if data.status.voice == "Ready" {
        p.success()
    } else {
        k.c.text_accent
    };
    let header = button(p, app_label!("Open "))
        .h(56.0)
        .grow(1.0)
        .min_w(0.0)
        .child(el().size(36.0, 36.0).pixels(&s.icon).a11y_hidden())
        .child(
            col()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(app_label!(""))
                        .font(TextStyle::new(16.0, 650.0))
                        .color(k.c.text_base),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(el().size(6.0, 6.0).radius(3.0).fill(color))
                        .child(
                            text(data.status.label())
                                .font(TextStyle::new(12.0, 460.0))
                                .color(k.c.text_muted)
                                .truncate(),
                        ),
                ),
        )
        .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Open(Tab::Home)));
    let mut top = row().center_y().child(header);
    if let Some(permission) = repair {
        let label = match permission {
            Permission::Microphone => "Mic access",
            Permission::Accessibility => "Enable shortcuts",
        };
        top = top.child(
            button(p, label)
                .fill(k.c.layer_02)
                .child(text(label).font(k.ty.ui_medium).color(k.c.text_accent))
                .on_press(move |s: &mut Panel, _: &mut Tx| {
                    (s.dispatch)(Action::Repair(permission))
                }),
        );
    }
    let mic = button(p, "Microphone")
        .h(48.0)
        .child(icon(&MIC, 16.0).color(k.c.icon_base).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text("Microphone").font(k.ty.ui).color(k.c.text_base))
                .child(
                    text(data.microphone.as_deref().unwrap_or("Automatic"))
                        .font(TextStyle::new(12.0, 440.0))
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        )
        .child(icon(&NEXT, 14.0).color(k.c.icon_muted).a11y_hidden())
        .on_press(|s: &mut Panel, _: &mut Tx| s.picking = true);
    let shortcut = |mac, other| {
        text(if cfg!(target_os = "macos") {
            mac
        } else {
            other
        })
        .font(k.ty.text_xsmall)
        .color(k.c.text_faint)
    };
    let shell = shell
        .child(top)
        .child(divider(p))
        .child(mic)
        .child(toggle(
            p,
            &SPEECH,
            "Voice Isolation",
            data.isolation,
            Action::Isolation,
        ))
        .child(toggle(
            p,
            &PIN,
            "Always show pill",
            data.pinned,
            Action::Pin,
        ))
        .child(
            item(
                p,
                &HAND,
                if data.paused {
                    app_label!("Resume ")
                } else {
                    app_label!("Pause ")
                },
            )
            .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Pause)),
        )
        .child(divider(p));
    #[cfg(target_os = "macos")]
    let shell = shell.child(
        item(p, &crate::settings::controls::ACTIVITY, "Activity")
            .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Open(Tab::Activity))),
    );
    shell
        .child(
            item(
                p,
                &HISTORY,
                if cfg!(target_os = "macos") {
                    "History"
                } else {
                    "Recent activity"
                },
            )
            .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Open(Tab::History))),
        )
        .child(
            item(p, &SLIDERS, "Settings")
                .child(shortcut("⌘,", "Ctrl+,"))
                .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Open(Tab::General))),
        )
        .child(
            item(p, &POWER, app_label!("Quit "))
                .child(shortcut("⌘Q", "Ctrl+Q"))
                .on_press(|s: &mut Panel, _: &mut Tx| (s.dispatch)(Action::Quit)),
        )
}
