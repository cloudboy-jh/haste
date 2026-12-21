use super::*;
use haste_core::remote::{Control, Device, Status};

impl SettingsState {
    pub(crate) fn set_remote(&mut self, status: Status) {
        if status.code != self.remote.code {
            self.code_confirmed = false;
        }
        self.remote = status;
    }
}

pub(super) fn page(s: &SettingsState, p: Paint) -> El {
    let status = &s.remote;
    let mut sharing = p.surface("local-network").child(p.action_switch(
        &ROUTE,
        "Share this Mac",
        if std::env::var_os("HASTE_INSTANCE").is_some() {
            "Allow a paired iPhone to connect over the local network. Haste Dev keeps the pairing but turns sharing off after each restart."
        } else {
            "Make this Mac discoverable on the local network. Only a paired iPhone can send commands."
        },
        status.enabled,
        |s| {
            s.emit(UiAction::Remote(if s.remote.enabled {
                Control::Disable
            } else {
                Control::Enable
            }))
        },
    ));
    if let Some(error) = &status.error {
        sharing = sharing.child(
            p.caption(error)
                .color(p.k.c.danger.fg)
                .role("status")
                .px(16.0)
                .pb(12.0),
        );
    }
    let phone = if let Some(device) = &status.device {
        paired(p, device)
    } else if status.pairing {
        pairing(s, p)
    } else {
        let (hint, action) = if status.enabled {
            (
                "Connect both devices to the same network, then start pairing here.",
                p.button("Pair iPhone", |s| {
                    s.emit(UiAction::Remote(Control::StartPairing))
                }),
            )
        } else {
            ("Turn on sharing to pair an iPhone.", el())
        };
        p.surface("unpaired")
            .child(p.item(&PHONE, "No iPhone paired", hint, action))
    };
    let mut scope = p.surface("device-access");
    if let Some(device) = &status.device {
        scope = scope.child(p.action_switch(
            &icons::SHIELD,
            "Desktop intelligence",
            "Use this Mac’s AI provider for questions. Other desktop tasks need your approval on this Mac before they start.",
            device.intelligence,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetIntelligence(!phone.intelligence)));
                }
            },
        ));
        scope = scope.child(p.action_switch(
            &ROUTE,
            "Remote controls",
            "Share app icons, windows, displays, task status and playing tracks. Allow background window layout, playback and speaker controls.",
            device.expanded,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetAccess(!phone.expanded)));
                }
            },
        ));
    }
    let scope = scope.child(p.item(
        &icons::SHIELD,
        "Brave tabs",
        "A paired iPhone can open one blank tab in the background if you’ve allowed Brave and paired Haste Tabs.",
        p.button("Review access", |s| s.navigate(Tab::Automation)),
    ));
    p.page("devices")
        .child(p.section("Local network", sharing))
        .child(p.section("iPhone", phone))
        .child(p.section("Allowed commands", scope))
}

fn pairing(s: &SettingsState, p: Paint) -> El {
    let cancel = p.button("Cancel", |s| {
        s.emit(UiAction::Remote(Control::CancelPairing))
    });
    let panel = p.surface("pairing");
    let Some(code) = &s.remote.code else {
        return panel.child(p.item(
            &PHONE,
            "Waiting for iPhone…",
            "Open Haste on your iPhone and select this Mac.",
            cancel,
        ));
    };
    let mut actions = row().center_y().gap(8.0).child(cancel);
    let hint = if s.code_confirmed {
        "Waiting for confirmation on your iPhone…"
    } else {
        let displayed = code.clone();
        actions = actions.child(p.button("Codes match", move |s| {
            if s.remote.code.as_ref() == Some(&displayed) && !s.code_confirmed {
                s.code_confirmed = true;
                s.emit(UiAction::Remote(Control::Confirm(displayed.clone())));
            }
        }));
        "Confirm on both devices only if the codes match. Otherwise, cancel."
    };
    panel
        .child(p.item(&icons::LOCK, "Compare pairing codes", hint, actions))
        .child(
            text(code.as_str())
                .role("status")
                .font(TextStyle::new(24.0, 600.0).tracking(1.5).lh(32.0))
                .color(p.k.c.text_accent)
                .ml(44.0)
                .pb(16.0),
        )
}

fn paired(p: Paint, device: &Device) -> El {
    let (state, color) = if device.connected {
        ("Connected", p.success())
    } else {
        ("Disconnected", p.k.c.text_muted)
    };
    let connection = row()
        .center_y()
        .gap(8.0)
        .role("status")
        .child(el().size(8.0, 8.0).radius(4.0).fill(color).a11y_hidden())
        .child(p.value(state));
    p.group(
        "paired",
        [
            p.item(&PHONE, &device.name, &device.model, connection),
            p.item(
                &HISTORY,
                &format!("Last seen: {}", local_time(device.last_seen)),
                "Forgetting this iPhone ends access immediately.",
                p.button("Forget iPhone", |s| {
                    s.emit(UiAction::Remote(Control::Revoke))
                }),
            ),
        ],
    )
}

fn local_time(seconds: u64) -> String {
    let mut time = std::mem::MaybeUninit::uninit();
    // SAFETY: localtime_r writes one tm to our buffer on success; it owns no resources.
    let time = unsafe {
        if libc::localtime_r(&(seconds as libc::time_t), time.as_mut_ptr()).is_null() {
            return "Unknown".into();
        }
        time.assume_init()
    };
    format!(
        "{:04}-{:02}-{:02} at {:02}:{:02}",
        time.tm_year + 1900,
        time.tm_mon + 1,
        time.tm_mday,
        time.tm_hour,
        time.tm_min,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn new_pairing_code_requires_fresh_confirmation_and_sharing_off_allows_revoke() {
        let (tx, rx) = std::sync::mpsc::channel();
        let state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Settings::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(move |action| tx.send(action).unwrap()),
            },
        );
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("Devices");
        rt.click("Share this Mac");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::Enable))
        ));
        for code in ["abcd-0123-4567", "fedc-ba98-7654"] {
            rt.update(move |s, _| {
                s.set_remote(Status {
                    enabled: true,
                    pairing: true,
                    code: Some(code.into()),
                    ..Status::default()
                });
            });
            rt.frame(0.0);
            rt.click_by_role("button", "Codes match");
            assert!(
                matches!(rx.try_recv(), Ok(UiAction::Remote(Control::Confirm(value))) if value == code)
            );
        }
        rt.update(|s, _| {
            s.set_remote(Status {
                device: Some(Device {
                    name: "Home iPhone".into(),
                    model: "iPhone".into(),
                    connected: false,
                    last_seen: 1_800_000_000,
                    expanded: false,
                    intelligence: false,
                }),
                ..Status::default()
            });
        });
        rt.frame(0.0);
        rt.click("Desktop intelligence");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetIntelligence(true)))
        ));
        rt.click("Remote controls");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetAccess(true)))
        ));
        rt.click_by_role("button", "Forget iPhone");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::Revoke))
        ));
    }
}
