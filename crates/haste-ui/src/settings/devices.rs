use super::*;
use haste_core::remote::{Control, Device, Status};

#[derive(Default)]
pub(super) struct Options {
    #[cfg(target_os = "macos")]
    advanced: bool,
    #[cfg(target_os = "macos")]
    confirm_review: bool,
    confirm_forget: bool,
}

impl SettingsState {
    pub(crate) fn set_remote(&mut self, status: Status) {
        if status.code != self.remote.code {
            self.code_confirmed = false;
        }
        // A confirmation belongs to the displayed pairing and grants, not
        // to a later phone or a different set of prerequisites.
        match (&self.remote.device, &status.device) {
            (Some(old), Some(new)) if old.name == new.name && old.model == new.model => {
                #[cfg(target_os = "macos")]
                if (old.activity, old.direct, old.review_plans)
                    != (new.activity, new.direct, new.review_plans)
                {
                    self.device_options.confirm_review = false;
                }
            }
            _ => self.device_options = Options::default(),
        }
        self.remote = status;
    }
}

pub(super) fn page(s: &SettingsState, p: Paint) -> El {
    let status = &s.remote;
    let mut sharing = p.surface("local-network").child(p.action_switch(
        &ROUTE,
        if cfg!(windows) { "Share this PC" } else { "Share this Mac" },
        if cfg!(windows) {
            if std::env::var_os("HASTE_DEV_RUNNER").is_some() {
                "Share this PC on the local network while Haste Dev is running."
            } else {
                "Share this PC on the local network, even after you quit Haste. Turn this off to disconnect your iPhone."
            }
        } else if std::env::var_os("HASTE_INSTANCE").is_some() {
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
    let mut page = p.page("devices");
    if let Some(device) = &status.device {
        page = page
            .child(paired(s, p, device))
            .child(permissions(s, p, device))
            .child(p.section("Local network", sharing));
    } else {
        let phone = if status.pairing {
            pairing(s, p)
        } else {
            let (hint, action) = if status.enabled {
                (
                    if cfg!(windows) {
                        "Connect both devices to the same local network."
                    } else {
                        "Use the same Wi-Fi, then choose Pair a computer in Haste on iPhone."
                    },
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
        page = page
            .child(p.section("Local network", sharing))
            .child(p.section("Pairing", phone));
    }
    if status.error.is_some() || !status.device.as_ref().is_some_and(|d| d.connected) {
        let help = p.surface("network-help").padding(16.0).gap(8.0)
            .child(p.caption("Use the same Wi-Fi, not a guest network. On iPhone, allow Haste in Settings → Privacy & Security → Local Network."))
            .child(p.caption(if cfg!(windows) {
                "On Windows, check that the firewall allows Haste on your private network. Keep the firewall on."
            } else {
                "On Mac, open System Settings → Network → Firewall → Options. Allow incoming connections for Haste or Haste Dev, whichever you’re using. Keep the firewall on."
            }));
        let help = if status.device.is_some() && !status.enabled {
            help.child(p.caption(
                "Turn on sharing to reconnect. To pair a different iPhone, forget this one first.",
            ))
        } else {
            help
        };
        page = page.child(p.section("Can’t connect?", help));
    }
    page
}

#[cfg(windows)]
fn permissions(_: &SettingsState, p: Paint, device: &Device) -> El {
    let [activity, agent_answers, file_names, direct] = activity_access(p, device);
    p.section(
        "iPhone access",
        p.group(
            "device-access",
            [
                p.action_switch(
                    &MONITOR,
                    "System uptime",
                    "Let this iPhone ask “How long has this PC been running?” Haste reads the answer locally.",
                    device.uptime,
                    |s| {
                        if let Some(phone) = &s.remote.device {
                            s.emit(UiAction::Remote(Control::SetUptime(!phone.uptime)));
                        }
                    },
                ),
                p.action_switch(
                    &SLIDERS,
                    "System readings",
                    "Let this iPhone check CPU, memory, storage, network, displays, running apps, and what’s playing locally. Zero model calls.",
                    device.system_info,
                    |s| {
                        if let Some(phone) = &s.remote.device {
                            s.emit(UiAction::Remote(Control::SetSystemInfo(!phone.system_info)));
                        }
                    },
                ),
                p.action_switch(
                    &SPEAKER,
                    "Media and volume",
                    "Let this iPhone adjust PC speaker volume, mute, or control supported music players like Spotify.",
                    device.media,
                    |s| {
                        if let Some(phone) = &s.remote.device {
                            s.emit(UiAction::Remote(Control::SetMedia(!phone.media)));
                        }
                    },
                ),
                activity,
                agent_answers,
                file_names,
                direct,
                if device.direct {
                    p.action_switch(
                        &CURSOR,
                        "OMP replies",
                        "Send follow-ups, answer preference questions and stop supported turns in linked OMP terminals. Approvals stay in OMP.",
                        device.omp_replies,
                        |s| {
                            if let Some(phone) = s.remote.device.as_ref().filter(|d| d.direct) {
                                s.emit(UiAction::Remote(Control::SetOmpReplies(!phone.omp_replies)));
                            }
                        },
                    )
                } else {
                    p.item(&CURSOR, "OMP replies", "Turn on Direct work first.", p.value("Off"))
                },
            ],
        ),
    )
}

#[cfg(target_os = "macos")]
fn permissions(s: &SettingsState, p: Paint, device: &Device) -> El {
    let mut access = col()
        .key("device-access")
        .child(p.action_switch(
            &icons::SHIELD,
            "Review plans",
            if device.review_plans {
                "Accept or decline Haste plans on this iPhone. Sensitive actions still need this Mac. Turning this off leaves View Activity and Direct work on."
            } else {
                "Share task details so this iPhone can accept or decline Haste plans. Sensitive actions still need approval on this Mac."
            },
            device.review_plans,
            |s| {
                let Some(phone) = &s.remote.device else { return };
                if phone.direct {
                    s.emit(UiAction::Remote(Control::SetReviewPlans(!phone.review_plans)));
                } else {
                    s.device_options.confirm_review ^= true;
                    s.device_options.confirm_forget = false;
                }
            },
        ));
    if s.device_options.confirm_review {
        let (detail, action) = if device.activity {
            (
                "Review plans also needs Direct work. This lets your iPhone reply, follow up, dismiss results and stop supported tasks.",
                "Allow both",
            )
        } else {
            (
                "Review plans also needs View Activity and Direct work. This shares task titles, projects, models, workers and results, and lets your iPhone reply, follow up, dismiss results and stop supported tasks.",
                "Allow all three",
            )
        };
        access = access.child(
            p.surface("review-consent")
                .padding(16.0)
                .gap(10.0)
                .child(p.caption(detail))
                .child(p.caption("Desktop intelligence stays separate. It’s needed to start new AI tasks from this iPhone."))
                .child(
                    row().gap(8.0).child(spacer())
                        .child(p.button("Cancel", |s| s.device_options.confirm_review = false))
                        .child(p.button(action, |s| {
                            if std::mem::take(&mut s.device_options.confirm_review) {
                                s.emit(UiAction::Remote(Control::EnableReviewPlansWithPrerequisites));
                            }
                        })),
                ),
        );
    }
    let advanced = s.device_options.advanced;
    access = access
        .child(p.divider())
        .child(p.action_switch(
            &MONITOR,
            "Remote controls",
            "Share apps, windows, displays, task status and tracks. Allow window layout, playback and speaker controls.",
            device.expanded,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetAccess(!phone.expanded)));
                }
            },
        ))
        .child(p.divider())
        .child(p.item(
            &SLIDERS,
            "Advanced access",
            "Activity, Agent answers, Direct work, apps, dictation, intelligence and profile.",
            p.button(if advanced { "Hide" } else { "Show" }, |s| s.device_options.advanced ^= true)
                .label(if advanced { "Hide advanced access" } else { "Show advanced access" }),
        ));
    if advanced {
        access = access.child(advanced_access(p, device));
    }
    access
}

fn activity_access(p: Paint, device: &Device) -> [El; 4] {
    [
        p.action_switch(
            &ACTIVITY,
            "View Activity",
            if cfg!(windows) {
                "Share task titles, projects, models, workers, progress and results, including linked OMP terminals. Turning this off clears all Activity permissions."
            } else {
                "Share titles, projects, models, workers, progress and test counts. Turning this off clears all Activity permissions, including Review plans."
            },
            device.activity,
            |s| {
                if let Some(phone) = &s.remote.device {
                    s.emit(UiAction::Remote(Control::SetActivity(!phone.activity)));
                }
            },
        ),
        if device.activity {
            p.action_switch(
                &SPARKLES,
                "Agent answers",
                "Show the final answer when you open a finished task on this iPhone. Answers can include code and file names even when File names is off.",
                device.agent_answers,
                |s| {
                    if let Some(phone) = s.remote.device.as_ref().filter(|d| d.activity) {
                        s.emit(UiAction::Remote(Control::SetAgentAnswers(!phone.agent_answers)));
                    }
                },
            )
        } else {
            p.item(&SPARKLES, "Agent answers", "Turn on View Activity first.", p.value("Off"))
        },
        if device.activity {
            p.action_switch(
                &icons::FILE_DOCUMENT,
                "File names",
                "Show files read or edited and line counts in task details. No folders or file contents.",
                device.file_names,
                |s| {
                    if let Some(phone) = &s.remote.device {
                        if phone.activity {
                            s.emit(UiAction::Remote(Control::SetFileNames(!phone.file_names)));
                        }
                    }
                },
            )
        } else {
            p.item(&icons::FILE_DOCUMENT, "File names", "Turn on View Activity first.", p.value("Off"))
        },
        if device.activity {
            p.action_switch(
                &CURSOR,
                "Direct work",
                if cfg!(windows) {
                    "Send follow-ups to Compi, stop Haste tasks and clear results. Turning this off also turns off OMP replies."
                } else {
                    "Reply, dismiss items, clear results and stop supported tasks. Turning this off also turns off Review plans."
                },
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
            p.item(
                &CURSOR,
                "Direct work",
                if cfg!(windows) {
                    "Turn on View Activity first to send Compi follow-ups, stop Haste tasks or clear results."
                } else {
                    "Turn on View Activity first to reply, follow up or stop supported tasks. Approvals stay on this Mac."
                },
                p.value("Off"),
            )
        },
    ]
}

#[cfg(target_os = "macos")]
fn advanced_access(p: Paint, device: &Device) -> El {
    let [activity, agent_answers, file_names, direct] = activity_access(p, device);
    p.group("advanced-access", [
        activity,
        agent_answers,
        file_names,
        direct,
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
            if cfg!(windows) {
                "On iPhone, choose “Pair a computer” and select this PC. Already paired? Tap the computer name on Home and choose “Pair another computer”."
            } else {
                "Open Haste on iPhone, tap Pair a Mac and select this Mac."
            },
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

fn paired(s: &SettingsState, p: Paint, device: &Device) -> El {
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
    let controls = row().center_y().gap(12.0).child(connection);
    let controls = if s.device_options.confirm_forget {
        controls
            .child(
                p.button("Cancel", |s| s.device_options.confirm_forget = false)
                    .key("cancel-forget"),
            )
            .child(
                p.button("End access", |s| {
                    if std::mem::take(&mut s.device_options.confirm_forget) {
                        s.emit(UiAction::Remote(Control::Revoke));
                    }
                })
                .key("end-access"),
            )
    } else {
        controls.child(
            p.button("Forget iPhone", |s| {
                s.device_options.confirm_forget = true;
                #[cfg(target_os = "macos")]
                {
                    s.device_options.confirm_review = false;
                }
            })
            .key("forget-phone"),
        )
    };
    let detail = if s.device_options.confirm_forget {
        "Access ends immediately. You’ll need to pair again.".to_owned()
    } else {
        format!(
            "{} · Last seen: {}",
            device.model,
            local_time(device.last_seen)
        )
    };
    p.surface("paired")
        .child(p.item(&PHONE, &device.name, &detail, controls))
}

pub(crate) fn local_time(seconds: u64) -> String {
    let mut time = std::mem::MaybeUninit::uninit();
    // SAFETY: both calls write one tm to our buffer on success.
    let time = unsafe {
        #[cfg(windows)]
        let failed = libc::localtime_s(time.as_mut_ptr(), &(seconds as libc::time_t)) != 0;
        #[cfg(target_os = "macos")]
        let failed = libc::localtime_r(&(seconds as libc::time_t), time.as_mut_ptr()).is_null();
        if failed {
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
        rt.click_by_role("button", "Devices");
        rt.click(if cfg!(windows) {
            "Share this PC"
        } else {
            "Share this Mac"
        });
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::Enable))
        ));
        rt.update(|s, _| {
            s.set_remote(Status {
                enabled: true,
                ..Default::default()
            })
        });
        rt.frame(0.0);
        rt.click_by_role("button", "Pair iPhone");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::StartPairing))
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
        #[cfg(windows)]
        {
            rt.click_by_role("switch", "System uptime");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(Control::SetUptime(true)))
            ));
            rt.click_by_role("switch", "System readings");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(Control::SetSystemInfo(true)))
            ));
            rt.click_by_role("switch", "Media and volume");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(Control::SetMedia(true)))
            ));
        }
        #[cfg(target_os = "macos")]
        {
            rt.click_by_role("switch", "Review plans");
            assert!(rx.try_recv().is_err());
            rt.click_by_role("button", "Cancel");
            assert!(rx.try_recv().is_err());
            rt.click_by_role("switch", "Review plans");
            rt.update(|_, tx| tx.scroll_into_view("review-consent"));
            rt.frame(0.0);
            rt.click_by_role("button", "Allow all three");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(
                    Control::EnableReviewPlansWithPrerequisites
                ))
            ));
            assert!(rx.try_recv().is_err());
            rt.update(|s, tx| {
                let phone = s.remote.device.as_mut().unwrap();
                phone.activity = true;
                phone.direct = true;
                phone.review_plans = true;
                tx.scroll_into_view("Review plans");
            });
            rt.frame(0.0);
            rt.click_by_role("switch", "Review plans");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(Control::SetReviewPlans(false)))
            ));
            assert!(rx.try_recv().is_err());
            rt.update(|s, tx| {
                let phone = s.remote.device.as_mut().unwrap();
                phone.activity = false;
                phone.direct = false;
                phone.review_plans = false;
                tx.scroll_into_view("Remote controls");
            });
            rt.frame(0.0);
            rt.click("Remote controls");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(Control::SetAccess(true)))
            ));
            rt.click_by_role("button", "Show advanced access");
        }
        rt.update(|_, tx| tx.scroll_into_view("View Activity"));
        rt.frame(0.0);
        rt.click_by_role("switch", "View Activity");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetActivity(true)))
        ));
        // Wait for the host to confirm access before exposing dependent grants.
        assert!(rt.find_all_by_role("switch", "Agent answers").is_empty());
        assert!(rt.find_all_by_role("switch", "File names").is_empty());
        assert!(rt.find_all_by_role("switch", "Direct work").is_empty());
        rt.update(|s, _| s.remote.device.as_mut().unwrap().activity = true);
        rt.frame(0.0);
        rt.update(|_, tx| tx.scroll_into_view("Agent answers"));
        rt.frame(0.0);
        rt.click_by_role("switch", "Agent answers");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetAgentAnswers(true)))
        ));
        rt.update(|s, _| s.remote.device.as_mut().unwrap().agent_answers = true);
        rt.frame(0.0);
        rt.click_by_role("switch", "Agent answers");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetAgentAnswers(false)))
        ));
        rt.update(|_, tx| tx.scroll_into_view("File names"));
        rt.frame(0.0);
        rt.click_by_role("switch", "File names");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetFileNames(true)))
        ));
        rt.update(|_, tx| tx.scroll_into_view("Direct work"));
        rt.frame(0.0);
        rt.click_by_role("switch", "Direct work");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::SetDirect(true)))
        ));
        #[cfg(windows)]
        {
            assert!(rt.find_all_by_role("switch", "OMP replies").is_empty());
            rt.update(|s, _| s.remote.device.as_mut().unwrap().direct = true);
            rt.frame(0.0);
            rt.update(|_, tx| tx.scroll_into_view("OMP replies"));
            rt.frame(0.0);
            rt.click_by_role("switch", "OMP replies");
            assert!(matches!(rx.try_recv(), Ok(UiAction::Remote(Control::SetOmpReplies(true)))));
        }
        #[cfg(target_os = "macos")]
        {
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
            rt.update(|_, tx| tx.scroll_into_view("iphone-profile"));
            rt.frame(0.0);
            rt.click_by_role("switch", "Profile");
            assert!(matches!(
                rx.try_recv(),
                Ok(UiAction::Remote(Control::SetProfile(true)))
            ));
        }
        rt.update(|_, tx| tx.scroll_into_view("paired"));
        rt.frame(0.0);
        rt.click_by_role("button", "Forget iPhone");
        assert!(rx.try_recv().is_err());
        rt.click_by_role("button", "End access");
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Remote(Control::Revoke))
        ));
    }
}
