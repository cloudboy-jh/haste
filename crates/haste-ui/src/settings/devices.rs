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
            "Make this Mac discoverable on the local network. Haste Dev reconnects after a restart if Keychain allows access to this build."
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
                "Use the same Wi-Fi, then choose Pair a Mac in Haste on iPhone.",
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
    let mut page = p
        .page("devices")
        .child(p.section("Local network", sharing))
        .child(p.section("Pairing", phone));
    if let Some(device) = &status.device {
        page = page.child(p.section("Allowed on this iPhone", permissions(p, device)));
    }
    if status.error.is_some() || !status.device.as_ref().is_some_and(|d| d.connected) {
        let help = p.surface("network-help").padding(16.0).gap(8.0)
            .child(p.caption("Use the same Wi-Fi, not a guest network. On iPhone, allow Haste in Settings → Privacy & Security → Local Network."))
            .child(p.caption("On Mac, open System Settings → Network → Firewall → Options. Allow incoming connections for Haste or Haste Dev, whichever you’re using. Keep the firewall on."));
        let help = if status.device.is_some() && !status.enabled {
            help.child(p.caption("This Mac already has a pairing. Turn on sharing to reconnect. To replace the pairing, forget this iPhone here first."))
        } else {
            help
        };
        page = page.child(p.section("Can’t connect?", help));
    }
    page
}

fn permissions(p: Paint, device: &Device) -> El {
    p.group("device-access", [
        p.action_switch(
            &ACTIVITY,
            "View Activity",
            "Share titles, project labels, models, workers, task status, reported milestones and test counts. GitHub pull request links require separate opt-in. Task text, logs and your app list stay private. Turning this off also turns off Direct work.",
            device.activity,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetActivity(!phone.activity)));
                }
            },
        ),
        if device.activity {
            p.action_switch(
                &CURSOR,
                "Direct work",
                "Send follow-ups and answers that can start work. A supported OMP turn can also be stopped if that session enables HASTE_ALLOW_STOP=1. Permissions and approvals stay on this Mac.",
                device.direct,
                |s| {
                    if let Some(phone) = &s.remote.device {
                        if phone.activity {
                            s.emit(UiAction::Remote(Control::SetDirect(!phone.direct)));
                        }
                    }
                },
            )
        } else {
            p.item(&CURSOR, "Direct work", "Turn on View Activity first to allow follow-ups, answers and supported stop requests. Approvals stay on this Mac.", p.value("Off"))
        },
        p.action_switch(
            &MONITOR,
            "App control",
            "Open, show or minimize apps. Opening or showing an app brings it forward.",
            device.apps,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetApps(!phone.apps)));
                }
            },
        ),
        p.action_switch(
            &MIC,
            "Dictation",
            "Tap or hold to type in a Mac field. Slide right on the pill for Command. Typed requests are commands unless you start with “Dictate”.",
            device.dictation,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetDictation(!phone.dictation)));
                }
            },
        ),
        p.action_switch(
            &ROUTE,
            "Remote controls",
            "Share apps, windows, displays, task status and tracks. Allow window layout, playback and speaker controls.",
            device.expanded,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetAccess(!phone.expanded)));
                }
            },
        ),
        p.action_switch(
            &icons::SHIELD,
            "Desktop intelligence",
            "Ask this Mac’s AI provider or use Grok and ChatGPT in open tabs with browser access. Desktop context and browser chat require approval on this Mac.",
            device.intelligence,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetIntelligence(!phone.intelligence)));
                }
            },
        ),
        p.action_switch(
            &CHART,
            "Profile",
            "Let this iPhone view retained word and task counts, your most-used apps and personal vocabulary. No transcripts or task history.",
            device.profile,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetProfile(!phone.profile)));
                }
            },
        ).key("iphone-profile"),
        p.item(
            &BRAVE,
            "Background tabs in Brave",
            "A paired iPhone can open one blank background tab per request. This requires Haste Tabs in Brave, under Browser → Advanced.",
            p.button("Review browser", |s| s.navigate(Tab::Browser)),
        ),
    ])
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
            "Open Haste on iPhone, tap Pair a Mac and select this Mac.",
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
    let controls =
        row()
            .center_y()
            .gap(12.0)
            .child(connection)
            .child(p.button("Forget iPhone", |s| {
                s.emit(UiAction::Remote(Control::Revoke))
            }));
    p.surface("paired").child(p.item(
        &PHONE,
        &device.name,
        &format!(
            "{} · Last seen: {}\nForgetting this iPhone ends access immediately.",
            device.model,
            local_time(device.last_seen)
        ),
        controls,
    ))
}

pub(crate) fn local_time(seconds: u64) -> String {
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
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                ..Settings::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(move |action| tx.send(action).unwrap()),
            },
        );
        state.tab = Tab::General;
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click_by_role("button", "iPhone");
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
                    last_seen: 1_800_000_000,
                    ..Device::default()
                }),
                ..Status::default()
            });
        });
        rt.frame(0.0);
        rt.update(|_, tx| tx.scroll_into_view("View Activity"));
        rt.frame(0.0);
        rt.click_by_role("switch", "View Activity");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetActivity(true)))
        ));
        rt.update(|s, _| s.remote.device.as_mut().unwrap().activity = true);
        rt.frame(0.0);
        rt.update(|_, tx| tx.scroll_into_view("Direct work"));
        rt.frame(0.0);
        rt.click_by_role("switch", "Direct work");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetDirect(true)))
        ));
        rt.update(|_, tx| tx.scroll_into_view("App control"));
        rt.frame(0.0);
        rt.click("App control");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetApps(true)))
        ));
        rt.update(|_, tx| tx.scroll_into_view("Dictation"));
        rt.frame(0.0);
        rt.click("Dictation");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetDictation(true)))
        ));
        rt.update(|_, tx| tx.scroll_into_view("Desktop intelligence"));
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
        rt.update(|_, tx| tx.scroll_into_view("iphone-profile"));
        rt.frame(0.0);
        rt.click_by_role("switch", "Profile");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetProfile(true)))
        ));
        rt.update(|_, tx| tx.scroll_into_view("paired"));
        rt.frame(0.0);
        rt.click_by_role("button", "Forget iPhone");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::Revoke))
        ));
    }
}
