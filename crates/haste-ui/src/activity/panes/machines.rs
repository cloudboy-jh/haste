//! Computers are destinations, not sessions. Only a verified feed item can accept a reply.
mod contents;
use super::super::machine::Control;
use super::*;
use crate::settings::controls::{MONITOR, PHONE};
#[cfg(target_os = "macos")]
use crate::settings::home;
use haste_core::machines::{ssh::Host, terminal::Pane};
use rune::Pixels;
use std::sync::LazyLock;
use InventoryPage::*;

macro_rules! art {
    ($id:ident,$name:literal) => {
        static $id: LazyLock<Pixels> = LazyLock::new(|| {
            let image = rune::image::png_rgba8(include_bytes!(concat!(
                "../../../../../assets/machines/",
                $name,
                ".png"
            )))
            .expect("machine artwork");
            Pixels::from_rgba(image.width(), image.height(), image.into_raw())
        });
    };
}
art!(MAC, "mac");
art!(PC, "pc");
art!(SERVER, "server");
art!(TMUX, "tmux");
art!(WINDOWS_TERMINAL, "windows-terminal");
static ADD:Icon=Icon{name:"add-machine",view:24.,body:"<path fill='none' stroke='currentColor' stroke-width='1.6' stroke-linecap='round' d='M12 3v18M3 12h18'/>"};
static DOWN:Icon=Icon{name:"machine-open",view:24.,body:"<path fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' d='m6 9 6 6 6-6'/>"};
fn device(host: Option<&Host>, width: f32) -> El {
    let pixels = match host {
        None if cfg!(windows) => &PC,
        None => &MAC,
        Some(h) if h.windows => &PC,
        Some(_) => &SERVER,
    };
    el().size(width, width * 235. / 340.)
        .pixels(pixels)
        .a11y_hidden()
}
fn rule(p: Paint) -> El {
    el().h(p.hair).fill(p.k.c.border_muted).a11y_hidden()
}
fn muted(p: Paint, label: &str) -> El {
    text(label)
        .font(p.k.ty.ui)
        .color(p.k.c.text_muted)
        .min_w(0.)
        .truncate()
}
fn label(p: Paint, copy: &str) -> El {
    text(copy)
        .font(TextStyle::new(15.5, 555.).lh(21.))
        .color(p.k.c.text_base)
        .min_w(0.)
        .truncate()
}
fn subhead(p: Paint, copy: &str) -> El {
    heading(p, copy).font(TextStyle::new(19., 615.).lh(25.))
}
fn go(p: Paint, copy: &str, act: impl Fn(&mut SettingsState) + 'static) -> El {
    button(p, copy, act)
        .px(3.)
        .gap(6.)
        .h(34.)
        .child(text(copy).font(p.k.ty.ui_medium).color(p.k.c.text_accent))
        .child(icon(&NEXT, 15.).color(p.k.c.text_accent).a11y_hidden())
}
fn section_header(p: Paint, copy: &str) -> El {
    row()
        .h(44.)
        .center_y()
        .gap(12.)
        .child(subhead(p, copy))
        .child(spacer())
}
fn counts(w: &Workspace) -> String {
    let Some(feed) = w.snapshot() else {
        return String::new();
    };
    let waiting = w.attention();
    let working = feed.items.iter().filter(|i| i.state == "working").count();
    match (waiting, working) {
        (0, 0) => String::new(),
        (0, n) => format!("{n} working"),
        (n, m) => {
            let mut line = format!("{n} need{} you", if n == 1 { "s" } else { "" });
            if m > 0 {
                line.push_str(&format!(" · {m} working"));
            }
            line
        }
    }
}
fn computer(s: &SettingsState, p: Paint, host: Option<Host>) -> El {
    let w = &s.workspace;
    let d = &w.machine;
    let active = host == d.target;
    let name = match &host {
        None if d.local_name.is_empty() => crate::activity::this_computer(),
        None => &d.local_name,
        Some(h) => d.names.get(&h.alias).unwrap_or(&h.alias),
    };
    let state = if host.is_none() {
        crate::activity::this_computer()
    } else if active {
        match d.data {
            Some(Ok(_)) => "Connected",
            Some(Err(_)) => "Offline",
            None => "Connecting…",
        }
    } else {
        "Not connected"
    };
    let summary = if host.is_none() {
        counts(w)
    } else if let Some(data) = d.computer().filter(|_| active) {
        let count = data
            .sessions
            .iter()
            .filter(|i| i.state == "working")
            .count();
        if count > 0 {
            format!("{count} working")
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let mut info = col()
        .grow(1.)
        .min_w(0.)
        .gap(4.)
        .child(label(p, name).font(TextStyle::new(17., 600.).lh(23.)))
        .child(
            row()
                .center_y()
                .gap(7.)
                .child(el().size(7., 7.).radius(4.).fill(
                    if state == crate::activity::this_computer() || state == "Connected" {
                        p.success()
                    } else {
                        p.k.c.text_muted
                    },
                ))
                .child(muted(p, state)),
        );
    if !summary.is_empty() {
        info = info.child(
            muted(p, &summary)
                .font(TextStyle::new(12.5, 500.).lh(18.))
                .help(&summary)
                .color(if host.is_none() && w.attention() > 0 {
                    p.k.c.text_accent
                } else {
                    p.k.c.text_muted
                }),
        );
    }
    let key = host
        .as_ref()
        .map_or_else(|| "this-mac".into(), |h| format!("host-{}", h.alias));
    let art = device(host.as_ref(), 62.);
    let entry = button(p, format!("Inspect {name}"), move |s| {
        s.choose_machine(host.clone())
    })
    .key(key)
    .h(96.)
    .px(13.)
    .radius(15.)
    .gap(12.)
    .child(art)
    .child(info);
    selected(p, entry, active)
}
fn hosts(s: &SettingsState, p: Paint) -> El {
    let mut list = col().gap(5.).child(computer(s, p, None));
    for (alias, &windows) in &s.settings.machine_hosts {
        if let Ok(host) = Host::new(alias, windows) {
            list = list.child(computer(s, p, Some(host)));
        }
    }
    list
}
fn add(s: &SettingsState, p: Paint) -> El {
    let d = &s.workspace.machine;
    let mut kinds = row().gap(6.);
    for (win, name) in [(true, "Windows PC"), (false, "Ubuntu")] {
        kinds = kinds.child(selected(
            p,
            button(p, name, move |s| s.workspace.machine.windows = win)
                .h(35.)
                .child(p.value(name)),
            win == d.windows,
        ));
    }
    let mut form=col().gap(10.).px(10.).py(12.).child(heading(p,"Add a computer")).child(kinds)
        .child(p.field("SSH alias",&d.alias,|s|&mut s.workspace.machine.alias))
        .child(p.caption("Use a trusted SSH host with key access. Haste reads status only when selected. Terminal text requires a separate click."));
    if let Some(note) = &d.note {
        form = form.child(p.caption(note).color(p.k.c.danger.fg));
    }
    form.child(
        row()
            .gap(8.)
            .child(p.button("Connect", |s| {
                if s.preview || s.mercury.recording.is_some() {
                    return;
                }
                let d = &mut s.workspace.machine;
                let host = match Host::new(&d.alias.text, d.windows) {
                    Ok(host) => host,
                    Err(e) => {
                        d.note = Some(e);
                        return;
                    }
                };
                if s.settings
                    .machine_hosts
                    .keys()
                    .any(|n| n.eq_ignore_ascii_case(&host.alias))
                {
                    d.note = Some("Already added. Select it below.".into());
                    return;
                }
                s.settings
                    .machine_hosts
                    .insert(host.alias.clone(), host.windows);
                s.save();
                s.choose_machine(Some(host));
            }))
            .child(p.button("Cancel", |s| {
                s.workspace.machine.adding = false;
                s.workspace.machine.note = None;
            })),
    )
}
pub(super) fn list(s: &SettingsState, p: Paint) -> El {
    let d = &s.workspace.machine;
    let header = row()
        .h(74.)
        .pl(22.)
        .pr(16.)
        .center_y()
        .child(title(p, "Machines").font(TextStyle::new(25., 620.).lh(32.)))
        .child(spacer())
        .child(tool(p, "Add machine", &ADD, d.adding, |s| {
            let d = &mut s.workspace.machine;
            d.adding = !d.adding;
            d.note = None;
        }));
    let mut body = scroll("computers").px(11.);
    if d.adding {
        body = body.child(add(s, p));
    }
    body = body.child(hosts(s, p));
    let column = col().h_full().child(header).child(body);
    let device = s.remote.device.as_ref();
    let name = device
        .map(|dev| {
            if dev.model.is_empty() {
                dev.name.as_str()
            } else {
                dev.model.as_str()
            }
        })
        .unwrap_or("iPhone sharing");
    let state = if s.remote.error.is_some() {
        "Check sharing"
    } else if !s.remote.enabled {
        "Off"
    } else if device.is_some_and(|dev| dev.connected) {
        "Connected"
    } else if s.remote.pairing {
        "Pairing…"
    } else if device.is_some() {
        "Disconnected"
    } else {
        "Not paired"
    };
    let phone = button(p, "iPhone sharing", |s| s.navigate(Tab::Devices))
        .key("iPhone sharing")
        .h(68.)
        .px(0.)
        .gap(14.)
        .child(icon(&PHONE, 20.).color(p.k.c.icon_base))
        .child(
            col()
                .min_w(0.)
                .grow(1.)
                .gap(3.)
                .child(label(p, name))
                .child(muted(p, state).color(if state == "Connected" {
                    p.success()
                } else {
                    p.k.c.text_muted
                })),
        )
        .child(icon(&NEXT, 16.).color(p.k.c.icon_muted));
    column.child(
        col()
            .px(23.)
            .pb(20.)
            .child(rule(p))
            .child(
                heading(
                    p,
                    if cfg!(windows) {
                        "Sharing from this PC"
                    } else {
                        "Sharing from this Mac"
                    },
                )
                .color(p.k.c.text_muted)
                .pt(13.),
            )
            .child(phone),
    )
}

impl InventoryPage {
    fn label(self) -> &'static str {
        match self {
            Overview => "Overview",
            Apps => "Apps",
            Files => "Files",
            Terminals => "Terminals",
            Agents => "Agents",
            System => "System",
        }
    }
    fn supported(self, d: &Dashboard, data: &Computer) -> bool {
        match self {
            Apps => d.target.is_none() || !data.apps.is_empty(),
            Files => d.target.is_none(),
            Terminals => d.target.is_none() || !data.terminals.is_empty() || !data.panes.is_empty(),
            Agents => d.target.is_none() || !data.agents.is_empty() || !data.sessions.is_empty(),
            _ => true,
        }
    }
}
fn tabs(p: Paint, d: &Dashboard, data: &Computer, width: f32) -> El {
    let compact = width < 496.;
    let mut bar = row().flex_wrap().gap(if compact { 11. } else { 27. });
    for page in [Overview, Apps, Files, Terminals, Agents, System] {
        if !page.supported(d, data) && d.page != page {
            continue;
        }
        let active = d.page == page;
        let name = page.label();
        let color = if active {
            p.k.c.text_accent
        } else {
            p.k.c.text_muted
        };
        let mut tab = button(p, name, move |s| s.workspace.machine.switch(page))
            .checked(active)
            .key(format!("inventory-{name}"))
            .px(1.)
            .h(if compact { 36. } else { 51. })
            .child(
                text(name)
                    .font(TextStyle::new(
                        if compact { 13. } else { 15. },
                        if active { 605. } else { 495. },
                    ))
                    .color(color),
            );
        if active {
            tab = tab.child(
                el().pin(Some(0.), None, Some(0.), Some(0.))
                    .h(2.)
                    .fill(color),
            );
        }
        bar = bar.child(tab);
    }
    bar
}
fn options(s: &SettingsState, p: Paint) -> El {
    let mut menu = row().flex_wrap().gap(7.).py(8.);
    if let Some(host) = &s.workspace.machine.target {
        let alias = host.alias.clone();
        menu = menu.child(p.button("Remove computer", move |s| {
            if s.preview
                || s.mercury.recording.is_some()
                || s.workspace
                    .machine
                    .target
                    .as_ref()
                    .is_none_or(|h| h.alias != alias)
            {
                return;
            }
            s.settings.machine_hosts.remove(&alias);
            s.save();
            s.choose_machine(None);
        }));
    } else {
        for (name, tab) in [
            ("Voice & microphone", Tab::Voice),
            #[cfg(target_os = "macos")]
            ("Media playback", Tab::Media),
            ("Privacy & excluded apps", Tab::Privacy),
        ] {
            menu = menu.child(p.button(name, move |s| s.navigate(tab)));
        }
    }
    menu
}
fn reviewed_page(words: &str) -> Option<InventoryPage> {
    let words = words
        .trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .to_lowercase();
    let phrase = [
        "show me ",
        "show ",
        "list ",
        "check ",
        "open ",
        "what is ",
        "what’s ",
        "what's ",
    ]
    .iter()
    .find_map(|pre| words.strip_prefix(pre))
    .unwrap_or(&words);
    match phrase.strip_prefix("the ").unwrap_or(phrase) {
        "system" | "status" | "system status" | "cpu" | "cpu usage" | "memory" | "memory usage"
        | "disk" | "disk usage" | "services" | "network" | "processes" => Some(System),
        "apps" | "running apps" => Some(Apps),
        "terminals" | "terminal sessions" => Some(Terminals),
        "agents" | "agent sessions" => Some(Agents),
        "overview" => Some(Overview),
        _ => None,
    }
}
fn review(p: Paint, d: &Dashboard, words: &str) -> El {
    let mut body = col()
        .gap(12.)
        .pt(18.)
        .child(subhead(p, &format!("Review for {}", d.name())))
        .child(
            text(words)
                .color(p.k.c.text_base)
                .wrap_anywhere()
                .selectable(true),
        );
    if let Some(host) = &d.target {
        body = body.child(p.caption(&format!("SSH: {}", host.alias)).wrap_anywhere());
    }
    let mut actions = row().gap(8.).flex_wrap();
    if let Some(page) =
        reviewed_page(words).filter(|page| d.computer().is_some_and(|data| page.supported(d, data)))
    {
        let host = d.target.clone();
        let words = words.to_owned();
        actions = actions.child(p.button(&format!("Refresh {}", page.label()), move |s| {
            let d = &mut s.workspace.machine;
            if d.target == host
                && d.review.as_deref() == Some(&words)
                && d.computer().is_some_and(|data| page.supported(d, data))
            {
                d.switch(page);
            }
        }));
    } else {
        body = body.child(p.caption(
            "Not supported here. Try “Show system status” or “List terminals”. Nothing was sent.",
        ));
    }
    body.child(actions.child(p.button("Discard", |s| s.workspace.machine.review = None)))
}
pub(super) fn inventory(s: &SettingsState, p: Paint, width: f32, height: f32) -> El {
    let d = &s.workspace.machine;
    let compact = width < 560. || height < 520.;
    let margin = if compact { 20. } else { 42. };
    let inner = width - 2. * margin;
    let mut header = col().min_w(0.).grow(1.).gap(6.).child(
        title(p, d.name())
            .font(
                TextStyle::new(if compact { 23. } else { 29. }, 640.)
                    .tracking(-0.6)
                    .lh(if compact { 28. } else { 36. }),
            )
            .truncate(),
    );
    if let Some(data) = d.computer() {
        header = header.child(muted(p, &data.description).help(&data.description));
    }
    let mut top = row()
        .center_y()
        .gap(if compact { 10. } else { 18. })
        .h(if compact { 80. } else { 114. });
    if d.computer().is_some() {
        top = top.child(device(d.target.as_ref(), if compact { 75. } else { 109. }));
    }
    top = top.child(header).child(tool(
        p,
        "Machine options",
        &icons::OUTLINE_DOTS,
        d.menu,
        |s| {
            let d = &mut s.workspace.machine;
            d.menu = !d.menu;
        },
    ));
    let mut pane = col().px(margin).grow(1.).min_h(0.).child(top);
    if d.picking {
        return pane.child(
            scroll("voice-machines")
                .child(subhead(p, "Voice destination"))
                .child(hosts(s, p)),
        );
    }
    let Some(data) = d.computer() else {
        let mut body = scroll("machine-connection");
        if d.menu {
            body = body.child(options(s, p));
        }
        if let Some(Err(reason)) = &d.data {
            let title = if d.target.is_some() {
                format!("{} is offline", d.name())
            } else {
                format!("{} is unavailable", crate::activity::this_computer())
            };
            body = body.child(rule(p)).child(
                col()
                    .center()
                    .pt(if compact { 16. } else { 112. })
                    .gap(18.)
                    .child(device(d.target.as_ref(), 164.))
                    .child(subhead(p, &title).wrap_anywhere())
                    .child(
                        p.caption(reason)
                            .align(rune::Align::Center)
                            .max_w(420.)
                            .wrap_anywhere(),
                    )
                    .child(
                        rune_kit::Button::new("Reconnect")
                            .variant(rune_kit::ButtonVariant::Submit)
                            .on_press(|s: &mut SettingsState| {
                                s.choose_machine(s.workspace.machine.target.clone())
                            })
                            .build(p.k),
                    ),
            );
        } else {
            body = body.child(muted(p, "Connecting…"));
        }
        return pane.child(body);
    };
    pane = pane.child(tabs(p, d, data, inner)).child(rule(p));
    let mut body = scroll(&format!("machine-{}-{}", d.name(), d.page.label()))
        .scroll_edge_fade(16.)
        .pt(if compact { 8. } else { 15. });
    if d.menu {
        body = body.child(options(s, p));
    }
    if let Some(note) = d.note.as_deref().filter(|_| !d.adding) {
        body = body.child(
            row()
                .center_y()
                .gap(8.)
                .child(p.caption(note).role("status").min_w(0.).grow(1.))
                .child(p.button("Dismiss", |s| s.workspace.machine.note = None)),
        );
    }
    if let Some(words) = &d.review {
        return pane.child(body.child(review(p, d, words)));
    }
    pane.child(body.child(contents::page(s, p, data, inner)))
}

#[cfg(target_os = "macos")]
pub(super) fn voice(s: &SettingsState, p: Paint, cx: &Cx<SettingsState>) -> El {
    let d = &s.workspace.machine;
    let mut slot = col()
        .h(crate::settings::mercury_height(cx.window_size().1))
        .w_full()
        .center()
        .gap(4.);
    if let Some(recording) = s.mercury.recording {
        let instruction = if recording.locked {
            "Click to finish · Escape to cancel"
        } else {
            "Release to finish · Escape to cancel"
        };
        return slot
            .child(muted(p, &format!("Recording for {}", d.name())).color(p.k.c.text_accent))
            .child(home::mercury(s, p, cx.is_reduced_motion()))
            .child(muted(p, instruction).font(TextStyle::new(12.5, 470.).lh(18.)));
    }
    let label = if d.target.is_some() && d.computer().is_none() {
        format!(
            "{} · {}",
            d.name(),
            if d.data.is_some() {
                "Offline"
            } else {
                "Connecting…"
            }
        )
    } else {
        format!("Talk to {}", d.name())
    };
    let destination = button(p, "Voice destination", |s| {
        if s.mercury.recording.is_none() {
            s.workspace.select(None);
            let d = &mut s.workspace.machine;
            d.picking = !d.picking;
        }
    })
    .key("voice-target")
    .h(31.)
    .gap(6.)
    .max_w(332.)
    .child(muted(p, &label))
    .child(icon(&DOWN, 14.).color(p.k.c.icon_muted));
    if d.target.is_none() {
        slot = slot.pt(14.);
    }
    slot.child(home::mercury(s, p, cx.is_reduced_motion()))
        .child(destination)
}
