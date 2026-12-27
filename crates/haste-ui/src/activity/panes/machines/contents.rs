use super::*;
use crate::activity::machine::Application;
use haste_core::machines::mac::Playback;

fn app_icon(data: &Computer, name: &str, size: f32) -> El {
    let pixels = match name {
        "tmux" => Some(&*TMUX),
        "Compi" if data.compi_icon.is_some() => data.compi_icon.as_ref(),
        "Windows Terminal" | "WindowsTerminal" => Some(&*WINDOWS_TERMINAL),
        _ => data
            .apps
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .and_then(|a| a.icon.as_ref()),
    };
    match pixels {
        Some(image) => el().size(size, size).pixels(image).a11y_hidden(),
        None => tile(name, size),
    }
}
fn info(p: Paint, name: &str, detail: &str) -> El {
    let mut stack = col()
        .min_w(0.)
        .grow(1.)
        .gap(3.)
        .child(label(p, name).help(name));
    if !detail.is_empty() {
        stack = stack.child(muted(p, detail).help(detail));
    }
    stack
}
fn arrow(p: Paint, open: bool) -> El {
    icon(if open { &DOWN } else { &NEXT }, 16.)
        .color(p.k.c.icon_muted)
        .a11y_hidden()
}
fn page_link(p: Paint, page: InventoryPage, name: &str) -> El {
    go(p, name, move |s| s.workspace.machine.switch(page))
}
fn search(d: &Dashboard, p: Paint, name: &'static str) -> El {
    rune_kit::TextInput::new(&d.query)
        .label(name)
        .placeholder(name)
        .width(None)
        .clear_button()
        .on_edit(|s: &mut SettingsState| &mut s.workspace.machine.query)
        .on_change(|s: &mut SettingsState, _: &mut Tx| {
            let d = &mut s.workspace.machine;
            d.files = None;
            d.preview = None;
            d.full = false;
            d.expanded = None;
            d.more = 0;
        })
        .build(p.k)
        .key("inventory-query")
}
fn searchable(d: &Dashboard, p: Paint, heading: &str, placeholder: &'static str, width: f32) -> El {
    let field = search(d, p, placeholder);
    if width < 400. {
        col()
            .gap(8.)
            .child(subhead(p, heading))
            .child(field)
            .pb(10.)
    } else {
        section_header(p, heading)
            .child(col().w((width * 0.4).min(239.)).child(field))
            .pb(8.)
    }
}
fn matches(query: &str, parts: &[&str]) -> bool {
    query.is_empty()
        || parts
            .iter()
            .any(|value| value.to_lowercase().contains(query))
}
fn task_row(p: Paint, item: &Item, agents: bool, expanded: bool, remote: bool) -> El {
    let id = item.id.clone();
    let revision = item.revision.clone();
    let mut detail = identity(item).to_owned();
    if agents {
        if let Some(model) = &item.model {
            detail.push_str("  ·  ");
            detail.push_str(model);
        }
    }
    if let Some(project) = &item.project {
        detail.push_str("  ·  ");
        detail.push_str(project);
    }
    if !agents && !item.workers.is_empty() {
        detail.push_str("  ·  ");
        detail.push_str(&quantity(item.workers.len(), "worker"));
    }
    let key = format!("work-{id}");
    let expand = agents && !item.workers.is_empty();
    let color = ink(p, &item.state);
    let mark = if item.state == "waiting" {
        icon(&icons::SPEECH_BUBBLE, 16.).color(color)
    } else {
        el().size(12., 12.)
            .radius(6.)
            .border(1., color)
            .center()
            .child(el().size(6., 6.).radius(3.).fill(color))
    };
    let state = if item.available_action() == Some("follow_up") && item.state == "idle" {
        "Follow up"
    } else if item.state == "working"
        && progress::steps(item)
            .last()
            .is_some_and(|step| matches!(step.as_str(), "Test" | "Testing"))
    {
        "Testing"
    } else {
        status(&item.state)
    };
    let read_only = remote && agents && !expand;
    let mut entry = if read_only {
        row().center_y()
    } else {
        button(p, &item.title, move |s| {
            if remote != s.remote_machine() {
                return;
            }
            if remote && !agents {
                s.workspace.machine.switch(Agents);
                s.workspace.machine.expanded = Some(id.clone());
            } else if expand {
                s.workspace.machine.toggle(&id)
            } else {
                s.workspace.select_presented(&id, &revision)
            }
        })
    };
    entry = entry
        .key(key)
        .h(if agents { 76. } else { 68. })
        .px(0.)
        .gap(12.)
        .child(tile(identity(item), 34.))
        .child(info(p, &item.title, &detail))
        .child(
            row()
                .center_y()
                .gap(6.)
                .child(mark)
                .child(muted(p, state).color(color)),
        );
    if !read_only {
        entry = entry.child(arrow(p, expanded));
    }
    if !expand || !expanded {
        return entry;
    }
    let mut body = col()
        .pl(45.)
        .pb(12.)
        .child(muted(p, &quantity(item.workers.len(), "worker")));
    for worker in &item.workers {
        let detail = [worker.harness.as_deref(), worker.model.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        body = body.child(
            row()
                .center_y()
                .gap(10.)
                .py(9.)
                .child(cards::worker_tile(worker, p, 28.))
                .child(info(p, &worker.name, &detail))
                .child(muted(p, status(&worker.state)).color(ink(p, &worker.state))),
        );
    }
    if !remote {
        let id = item.id.clone();
        let revision = item.revision.clone();
        body = body.child(row().child(go(p, "View task", move |s| {
            if !s.remote_machine() {
                s.workspace.select_presented(&id, &revision)
            }
        })));
    }
    col().child(entry).child(body)
}

fn overview(s: &SettingsState, p: Paint, data: &Computer, width: f32) -> El {
    let w = &s.workspace;
    let d = &w.machine;
    let mut body = col();
    if d.target.is_none() {
        body = body.child(
            section_header(p, "Activity")
                .child(go(p, "View all", |s| s.navigate(Tab::Activity)).key("mac-activity")),
        );
        let mut shown = 0;
        if let Some(feed) = w.snapshot() {
            for item in feed.items.iter().filter(|i| section(i) < 3).take(2) {
                if shown != 0 {
                    body = body.child(rule(p).ml(46.));
                }
                body = body.child(task_row(p, item, false, false, false));
                shown += 1;
            }
        }
        if shown == 0 {
            body = body.child(
                p.caption(match &w.feed {
                    Some(Ok(_)) => "No active work.",
                    Some(Err(reason)) => reason,
                    None => "Checking activity…",
                })
                .py(12.),
            );
        }
        body = body.child(rule(p).mt(9.).mb(10.));
    }
    if data.sessions.iter().any(|i| section(i) < 2) {
        body = body.child(section_header(p, "Activity").child(page_link(p, Agents, "View all")));
        for item in data.sessions.iter().filter(|i| section(i) < 2).take(2) {
            body = body.child(task_row(p, item, false, false, true));
        }
        body = body.child(rule(p).mt(9.).mb(10.));
    }
    if !data.apps.is_empty() {
        let header = section_header(p, "Running apps").child(page_link(
            p,
            Apps,
            &format!("All {}", data.apps.len()),
        ));
        let n = ((width / 82.) as usize).clamp(3, 7);
        let mut strip = row().pt(12.).pb(21.);
        for (i, app) in data.apps.iter().take(n).enumerate() {
            if i != 0 {
                strip = strip.child(spacer());
            }
            let key = app_key(app);
            let name = app.name.clone();
            let app_button = button(p, format!("Inspect {name}"), move |s| {
                let d = &mut s.workspace.machine;
                d.switch(Apps);
                d.query = TextEdit::new(&name);
                d.expanded = Some(key.clone());
            })
            .w(68.)
            .px(0.)
            .center()
            .child(
                col()
                    .center()
                    .gap(6.)
                    .child(app_icon(data, &app.name, 43.))
                    .child(
                        muted(
                            p,
                            if matches!(app.name.as_str(), "WindowsTerminal" | "Windows Terminal") {
                                "Terminal"
                            } else {
                                &app.name
                            },
                        )
                        .max_w(68.)
                        .help(&app.name),
                    ),
            );
            strip = strip.child(app_button);
        }
        body = body.child(header).child(strip).child(rule(p).mb(10.));
    }
    if let Some(playback) = &data.playback {
        body = body
            .child(playing(p, data, playback, width))
            .child(rule(p).mt(18.).mb(10.));
    }
    if !data.displays.is_empty() {
        body = body.child(section_header(p, "Displays"));
        for (i, screen) in data.displays.iter().enumerate() {
            body = body.child(
                row()
                    .center_y()
                    .gap(12.)
                    .py(10.)
                    .child(icon(&MONITOR, 24.).color(p.k.c.icon_muted))
                    .child(info(p, &format!("Display {}", i + 1), screen)),
            );
        }
    }
    if d.target.is_some() {
        if !data.panes.is_empty() || !data.terminals.is_empty() {
            body = body.child(
                section_header(p, "Terminal sessions").child(page_link(p, Terminals, "View all")),
            );
            body = body
                .child(terminal_rows(d, p, data, "", 2))
                .child(rule(p).mt(12.).mb(10.));
        }
        if !data.agents.is_empty() && data.sessions.is_empty() {
            body = body
                .child(section_header(p, "Agent processes").child(page_link(p, Agents, "View all")))
                .child(muted(p, &data.agents.join("  ·  ")).pb(16.));
        }
        body = body
            .child(section_header(p, "System").child(page_link(p, System, "View system")))
            .child(metrics(p, data));
    }
    body
}

fn playing(p: Paint, data: &Computer, track: &Playback, width: f32) -> El {
    static PREV: Icon = Icon {
        name: "player-prev",
        view: 24.,
        body: "<path fill='currentColor' d='M4 4h3v16H4zM19 4v16L7 12z'/>",
    };
    static NEXT_TRACK: Icon = Icon {
        name: "player-next",
        view: 24.,
        body: "<path fill='currentColor' d='M17 4h3v16h-3zM5 4v16l12-8z'/>",
    };
    static PLAY: Icon = Icon {
        name: "player-play",
        view: 24.,
        body: "<path fill='currentColor' d='M6 3v18l14-9z'/>",
    };
    static PAUSE: Icon = Icon {
        name: "player-pause",
        view: 24.,
        body: "<path fill='currentColor' d='M5 3h5v18H5zM14 3h5v18h-5z'/>",
    };
    static DECREASE: Icon = Icon {
        name: "player-decrease",
        view: 24.,
        body: "<path stroke='currentColor' stroke-width='2' d='M4 12h16'/>",
    };
    let detail = if track.artist.is_empty() {
        track.player.clone()
    } else {
        format!("{} · {}", track.artist, track.player)
    };
    let title = row()
        .min_w(0.)
        .grow(1.)
        .center_y()
        .gap(12.)
        .child(app_icon(data, &track.player, 43.))
        .child(info(p, &track.title, &detail));
    let control = |action: &'static str, symbol: &'static Icon| {
        let player = track.player.clone();
        button(p, action, move |s| {
            if s.remote_machine()
                || s.workspace
                    .machine
                    .computer()
                    .and_then(|m| m.playback.as_ref())
                    .is_none_or(|t| t.player != player)
            {
                return;
            }
            s.machine_request(|epoch, ticket, _| MachineRequest::Control {
                epoch,
                ticket,
                control: Control::Media(player.clone(), action),
            })
        })
        .help(action)
        .px(0.)
        .size(38., 36.)
        .center()
        .child(icon(symbol, 20.).color(p.k.c.text_base))
    };
    let mut controls = row()
        .center_y()
        .gap(3.)
        .child(control("previous", &PREV))
        .child(if track.playing {
            control("pause", &PAUSE)
        } else {
            control("play", &PLAY)
        })
        .child(control("next", &NEXT_TRACK));
    if let Some(volume) = track.volume {
        controls = controls.child(control("volume down", &DECREASE).ml(12.));
        if width >= 580. {
            let track = row()
                .w(112.)
                .h(5.)
                .radius(3.)
                .fill(p.k.c.border_muted)
                .child(
                    el().w(1.12 * f32::from(volume))
                        .radius(3.)
                        .fill(p.k.c.text_accent),
                );
            controls = controls.child(track);
        }
        controls = controls
            .child(control("volume up", &ADD))
            .child(muted(p, &format!("{volume}%")));
    }
    let line = if width < 515. {
        col().gap(8.).child(title).child(controls)
    } else {
        row().gap(16.).center_y().child(title).child(controls)
    };
    col()
        .child(section_header(
            p,
            if track.playing {
                "Now playing"
            } else {
                "Paused"
            },
        ))
        .child(line.mt(9.))
}
fn app_key(app: &Application) -> String {
    app.process
        .map_or_else(|| app.name.clone(), |pid| pid.to_string())
}
fn apps(d: &Dashboard, p: Paint, data: &Computer, query: &str, width: f32) -> El {
    let mut body = col().child(searchable(d, p, "Running apps", "Search apps", width));
    let mut count = 0;
    for app in &data.apps {
        if !matches(query, &[&app.name]) {
            continue;
        }
        count += 1;
        let key = app_key(app);
        let open = d.expanded.as_ref() == Some(&key);
        let mut entry = if app.windows.is_empty() {
            row().center_y()
        } else {
            button(p, &app.name, move |s| s.workspace.machine.toggle(&key))
                .px(0.)
                .checked(open)
        };
        entry = entry
            .gap(12.)
            .h(65.)
            .child(app_icon(data, &app.name, 34.))
            .child(label(p, &app.name).grow(1.));
        if app.frontmost {
            entry = entry.child(muted(p, "Frontmost").color(p.success()));
        }
        if app.process.is_some() {
            entry = entry.child(muted(p, &quantity(app.windows.len(), "window")));
        }
        if !app.windows.is_empty() {
            entry = entry.child(arrow(p, open));
        }
        body = body.child(entry);
        if open {
            for win in &app.windows {
                let id = win.process;
                let window = win.id;
                let display = data
                    .displays
                    .get(win.display.saturating_sub(1))
                    .map(String::as_str)
                    .unwrap_or("");
                let row = row()
                    .pl(38.)
                    .center_y()
                    .gap(10.)
                    .py(9.)
                    .child(icon(&MONITOR, 21.).color(p.k.c.icon_muted))
                    .child(info(
                        p,
                        &format!("Window {window} · Display {}", win.display),
                        display,
                    ));
                body = body.child(row.child(p.button("Minimize", move |s| {
                    if !s.remote_machine() {
                        s.machine_request(|epoch, ticket, _| MachineRequest::Control {
                            epoch,
                            ticket,
                            control: Control::Minimize(id, window),
                        })
                    }
                })));
            }
        }
        body = body.child(rule(p).ml(46.));
    }
    if count == 0 {
        body = body.child(p.caption("No matching apps.").pt(18.));
    }
    body
}
fn files(s: &SettingsState, p: Paint, width: f32) -> El {
    let d = &s.workspace.machine;
    let mut line = row()
        .gap(10.)
        .center_y()
        .child(
            col()
                .min_w(0.)
                .grow(1.)
                .child(search(d, p, "Search project files")),
        );
    if !d.query.text.trim().is_empty() && !d.busy {
        line = line.child(p.button("Search", |s| {
            if s.remote_machine() || s.workspace.machine.page != Files {
                return;
            }
            s.machine_request(|epoch, ticket, d| {
                let query = d.query.text.trim().to_owned();
                d.files = Some((query.clone(), None));
                MachineRequest::Search {
                    epoch,
                    ticket,
                    query,
                }
            })
        }));
    }
    let mut body = col().child(line).child(
        row()
            .center_y()
            .child(go(p, "Project folders", |s| s.navigate(Tab::Projects)))
            .child(spacer())
            .child(muted(p, "Last modified")),
    );
    let Some((_, result)) = d.files.as_ref().filter(|(q, _)| q == d.query.text.trim()) else {
        return body.child(
            p.caption(
                "Search filenames in your configured project folders. File contents stay private.",
            )
            .pt(14.),
        );
    };
    let found = match result {
        None => return body.child(p.caption("Searching…")),
        Some(Err(e)) => return body.child(p.caption(e)),
        Some(Ok(found)) => found,
    };
    body = body.child(heading(p, &quantity(found.hits.len(), "result")).py(12.));
    if found.partial {
        body = body.child(p.caption("Partial results. Narrow your search or check folder access."));
    }
    for hit in &found.hits {
        let path = hit.path.display().to_string();
        let parent = hit
            .relative
            .parent()
            .unwrap_or(&hit.relative)
            .display()
            .to_string();
        let time = rune::LocalTime::at((hit.modified * 1000) as i64);
        let mut entry = row()
            .gap(12.)
            .center_y()
            .py(12.)
            .child(
                icon(if hit.folder { &FOLDER } else { &FILE }, 25.).color(if hit.folder {
                    ink(p, "working")
                } else {
                    p.k.c.text_accent
                }),
            )
            .child(info(
                p,
                &hit.path.file_name().unwrap_or_default().to_string_lossy(),
                &parent,
            ));
        if width > 430. {
            entry = entry.child(muted(
                p,
                &format!("{:04}-{:02}-{:02}", time.year, time.month, time.day),
            ));
        }
        body = body
            .child(entry.child(p.button("Copy path", move |s| {
                if !s.preview {
                    s.workspace.machine.note = Some(
                        haste_core::clipboard::copy_text(&path)
                            .map(|_| "Copied path.".into())
                            .unwrap_or_else(|e| e.message),
                    );
                }
            })))
            .child(rule(p).ml(38.));
    }
    body
}
static FOLDER: Icon = Icon {
    name: "machine-folder",
    view: 24.,
    body: "<path fill='currentColor' d='M2 4h8l2 3h10v13H2z'/>",
};
static FILE:Icon=Icon{name:"machine-file",view:24.,body:"<path stroke='currentColor' stroke-width='1.6' fill='none' d='M5 2h9l5 5v15H5zM14 2v6h5M8 12h8M8 16h6'/>"};

fn terminal_rows(d: &Dashboard, p: Paint, data: &Computer, query: &str, limit: usize) -> El {
    let mut body = col();
    let mut count = 0;
    let mut sessions: Vec<Vec<&Pane>> = vec![];
    let mut indices = HashMap::new();
    for pane in &data.panes {
        if !matches(
            query,
            &[
                &pane.app,
                &pane.session,
                &pane.window,
                &pane.label,
                if pane.attached {
                    "attached"
                } else {
                    "detached"
                },
            ],
        ) {
            continue;
        }
        let i = *indices
            .entry((&pane.app, &pane.session))
            .or_insert_with(|| {
                sessions.push(Vec::new());
                sessions.len() - 1
            });
        sessions[i].push(pane);
    }
    for group in sessions.iter().take(limit) {
        let first = group[0];
        let key = format!("{}:{}", first.app, first.session);
        let open = d.expanded.as_ref() == Some(&key);
        let n = group
            .iter()
            .map(|p| &p.window)
            .collect::<std::collections::HashSet<_>>()
            .len();
        let second = format!(
            "{} · {} · {}",
            first.app,
            quantity(n, if first.app == "tmux" { "window" } else { "tab" }),
            quantity(group.len(), "pane")
        );
        let overview = d.page == Overview;
        let mut entry = button(p, &first.session, move |s| {
            let d = &mut s.workspace.machine;
            if overview {
                d.switch(Terminals);
            }
            d.toggle(&key)
        })
        .key(format!("terminal-{}", first.id))
        .px(0.)
        .gap(13.)
        .h(65.)
        .child(app_icon(data, &first.app, 34.))
        .child(info(p, &first.session, &second));
        if first.app == "tmux" {
            entry = entry.child(
                muted(
                    p,
                    if first.attached {
                        "Attached"
                    } else {
                        "Detached"
                    },
                )
                .color(if first.attached {
                    p.success()
                } else {
                    p.k.c.text_muted
                }),
            );
        }
        body = body.child(entry.child(arrow(p, open)));
        if open {
            for pane in group {
                let chosen = d.preview.as_ref().filter(|(current, _)| current == *pane);
                let title = format!("{}  ›  {}", pane.window, pane.label);
                let pane = (*pane).clone();
                let view = go(
                    p,
                    if chosen.is_some() {
                        "Refresh"
                    } else {
                        "Preview"
                    },
                    move |s| {
                        if !s
                            .workspace
                            .machine
                            .computer()
                            .is_some_and(|c| c.panes.contains(&pane))
                        {
                            return;
                        }
                        s.machine_request(|epoch, ticket, d| {
                            d.preview = Some((pane.clone(), None));
                            MachineRequest::Capture {
                                epoch,
                                ticket,
                                host: d.target.clone(),
                                pane: pane.clone(),
                            }
                        })
                    },
                );
                let mut line = row()
                    .px(12.)
                    .gap(10.)
                    .center_y()
                    .child(
                        muted(p, &title)
                            .color(p.k.c.text_base)
                            .grow(1.)
                            .help(&title),
                    )
                    .child(view);
                if let Some((_, result)) = chosen {
                    line = line.child(p.button("Close", |s| {
                        s.workspace.machine.preview = None;
                        s.workspace.machine.full = false;
                    }));
                    let mut panel = col()
                        .radius(12.)
                        .border(p.hair, p.k.c.border_muted)
                        .fill(p.k.c.bg_deep)
                        .child(line.py(5.).fill(p.k.c.layer_02))
                        .child(rule(p));
                    match result {
                        None => panel = panel.child(p.caption("Reading screen…").padding(14.)),
                        Some(Err(e)) => panel = panel.child(p.caption(e).padding(14.)),
                        Some(Ok(screen)) => {
                            let screen = screen.trim_end_matches('\n');
                            let text = if d.full {
                                screen
                            } else {
                                screen
                                    .rmatch_indices('\n')
                                    .nth(7)
                                    .map_or(screen, |(idx, _)| &screen[idx + 1..])
                            };
                            panel = panel.child(
                                rune::text(text)
                                    .font(
                                        TextStyle::new(13.5, 400.)
                                            .family(rune::tok::Family::SystemMono)
                                            .lh(21.),
                                    )
                                    .color(p.k.c.text_base)
                                    .wrap_anywhere()
                                    .selectable(true)
                                    .padding(14.),
                            );
                        }
                    }
                    let mut foot = row()
                        .px(12.)
                        .center_y()
                        .child(muted(p, "Read only · Screen snapshot"))
                        .child(spacer());
                    if matches!(result,Some(Ok(text)) if text.trim_end_matches('\n').lines().nth(8).is_some())
                    {
                        foot =
                            foot.child(p.button(if d.full { "Collapse" } else { "Expand" }, |s| {
                                s.workspace.machine.full = !s.workspace.machine.full
                            }));
                    }
                    body = body.child(panel.child(foot.py(7.)).mt(8.).mb(8.));
                } else {
                    body = body.child(line.ml(32.).py(4.));
                }
            }
        }
        body = body.child(rule(p).ml(46.));
        count += 1;
    }
    let mut more = sessions.len() > limit;
    for (i, (name, detail)) in data.terminals.iter().enumerate() {
        if data.panes.iter().any(|p| p.app.eq_ignore_ascii_case(name))
            || !matches(query, &[name, detail])
        {
            continue;
        }
        if count >= limit {
            more = true;
            break;
        }
        body = body.child(
            row()
                .key(format!("terminal-host-{i}"))
                .gap(12.)
                .center_y()
                .h(60.)
                .child(app_icon(data, name, 32.))
                .child(info(p, name, detail)),
        );
        count += 1;
    }
    if count == 0 {
        body = body.child(p.caption("No matching terminals.").pt(12.));
    }
    if d.page == Terminals && more {
        body = body.child(p.button("Show more terminals", |s| s.workspace.machine.more += 30));
    }
    body
}
fn agents(s: &SettingsState, p: Paint, data: &Computer, query: &str, width: f32) -> El {
    let w = &s.workspace;
    let d = &w.machine;
    let remote = d.target.is_some();
    let mut body = col().child(searchable(
        d,
        p,
        if !remote || !data.sessions.is_empty() {
            "Agent sessions"
        } else {
            "Detected processes"
        },
        "Search agents",
        width,
    ));
    let mut count = 0;
    if !remote || !data.sessions.is_empty() {
        let sessions = if remote {
            data.sessions.as_slice()
        } else {
            w.snapshot().map_or(&[][..], |f| f.items.as_slice())
        };
        for item in sessions.iter().filter(|i| {
            i.source != "Haste"
                && i.harness != "Terminal"
                && (matches!(i.state.as_str(), "idle" | "working" | "waiting")
                    || i.available_action() == Some("follow_up"))
                && Card::new(s, i).matches(query)
        }) {
            body = body
                .child(task_row(
                    p,
                    item,
                    true,
                    d.expanded.as_ref() == Some(&item.id),
                    remote,
                ))
                .child(rule(p));
            count += 1;
        }
        if count == 0 {
            body = body.child(p.caption("No matching sessions.").py(14.));
        }
        body = body.child(section_header(p, "Detected processes"));
    }
    let mut shown = 0;
    for (i, name) in data
        .agents
        .iter()
        .enumerate()
        .filter(|(_, name)| matches(query, &[name]))
    {
        let harness = name.split(" · ").next().unwrap_or(name);
        body = body.child(
            row()
                .key(format!("Agents-{i}"))
                .center_y()
                .gap(12.)
                .h(53.)
                .child(tile(harness, 29.))
                .child(label(p, name)),
        );
        shown += 1;
    }
    if shown == 0 {
        body = body.child(p.caption("No matching processes."));
    } else {
        body = body.child(p.caption("A running process doesn’t confirm an active session."));
    }
    body
}
fn metrics(p: Paint, data: &Computer) -> El {
    let sys = &data.system;
    let mut meters = row().gap(22.).py(18.);
    for (name, value, color) in [
        ("CPU", sys.cpu, p.k.c.text_accent),
        ("Memory", sys.memory, ink(p, "working")),
        ("Disk", sys.disk, p.success()),
    ] {
        let Some(value) = value else { continue };
        let mut track = row().h(6.).radius(3.).fill(p.k.c.border_muted);
        if value > 0 {
            track = track.child(el().grow(value as f32).radius(3.).fill(color));
        }
        if value < 100 {
            track = track.child(el().grow((100 - value) as f32));
        }
        meters = meters.child(
            col()
                .min_w(0.)
                .grow(1.)
                .gap(12.)
                .child(
                    row()
                        .center_y()
                        .child(muted(p, name))
                        .child(spacer())
                        .child(p.value(&format!("{value}%"))),
                )
                .child(track),
        );
    }
    meters
}
fn system(d: &Dashboard, p: Paint, data: &Computer) -> El {
    let sys = &data.system;
    let mut body = col()
        .child(
            section_header(p, "Resource usage")
                .child(go(p, "Refresh", |s| s.workspace.machine.switch(System))),
        )
        .child(metrics(p, data))
        .child(rule(p).mt(16.).mb(16.));
    for (name, rows) in [
        ("Services", &sys.services),
        ("Processes", &sys.processes),
        ("Network", &sys.network),
    ] {
        if rows.is_empty() {
            continue;
        }
        let open = d.expanded.as_deref() == Some(name);
        body = body.child(
            button(p, name, move |s| s.workspace.machine.toggle(name))
                .px(0.)
                .h(58.)
                .child(label(p, name))
                .child(spacer())
                .child(muted(p, &rows.len().to_string()))
                .child(arrow(p, open)),
        );
        let limit = if open {
            30 + d.more
        } else if name == "Services" {
            3
        } else {
            0
        };
        for value in rows.iter().take(limit) {
            let mut line = row()
                .gap(12.)
                .center_y()
                .h(42.)
                .child(muted(p, value).grow(1.).help(value));
            if name == "Services" {
                line = line.child(muted(p, "Running").color(p.success()));
            }
            body = body.child(line);
        }
        if open && rows.len() > limit {
            body = body.child(p.button("Show more", |s| s.workspace.machine.more += 30));
        }
        body = body.child(rule(p));
    }
    body
}
pub(super) fn page(s: &SettingsState, p: Paint, data: &Computer, width: f32) -> El {
    let d = &s.workspace.machine;
    let query = d.query.text.trim().to_lowercase();
    match d.page {
        Overview => overview(s, p, data, width),
        Apps => apps(d, p, data, &query, width),
        Files => files(s, p, width),
        Agents => agents(s, p, data, &query, width),
        System => system(d, p, data),
        Terminals => col()
            .child(searchable(
                d,
                p,
                "Terminal sessions",
                "Search terminals",
                width,
            ))
            .child(terminal_rows(d, p, data, &query, 30 + d.more)),
    }
}
