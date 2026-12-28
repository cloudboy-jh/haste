//! Workspace layout, not screen contents. OSC 7501 is attributed program
//! status only; it never establishes a chat identity or an input capability.

use super::wire::{Layout, Listing, Record};
use super::{basename, digest, harness, permitted, scope, Item, Settings};
use crate::daemon::feed::{Evidence, Worker};
use std::collections::HashMap;

impl Layout {
    fn leaves(&self, index: &mut usize, visit: &mut impl FnMut(usize, &str)) {
        if self.kind == "split" {
            for child in [&self.first, &self.second].into_iter().flatten() {
                child.leaves(index, visit);
            }
        } else {
            *index += 1;
            if let ("pane", Some(surface)) = (self.kind.as_str(), &self.surface_id) {
                visit(*index, surface);
            }
        }
    }
}

pub(super) fn append(list: &Listing, endpoint: &str, policy: &Settings, items: &mut Vec<Item>) {
    let ws = &list.workspace;
    let mut surfaces: HashMap<_, _> = ws
        .surfaces
        .iter()
        .filter(|s| s.status == "running")
        .map(|s| (s.id.as_str(), s))
        .collect();
    let prefix = scope(endpoint);
    for (session, group) in ws.sessions.iter().enumerate() {
        for (tab, page) in group.tabs.iter().enumerate() {
            page.layout.leaves(&mut 0, &mut |pane, surface| {
                let Some(info) = surfaces.remove(surface) else {
                    return;
                };
                let records = list
                    .reports
                    .panes
                    .get(surface)
                    .filter(|(life, _)| life == &info.process_lifetime_id)
                    .map_or(&[][..], |(_, records)| records.as_slice());
                if records
                    .iter()
                    .filter_map(|r| r.app.as_deref())
                    .any(|app| !permitted(app, policy))
                {
                    return;
                }
                let key = digest((
                    endpoint,
                    &ws.server_id,
                    "terminal",
                    surface,
                    &info.process_lifetime_id,
                ));
                let id = format!("{prefix}{key}");
                let primary = records.iter().min_by_key(|r| match r.state.as_str() {
                    "blocked" => 0,
                    "working" => 1,
                    "error" => 2,
                    "done" => 3,
                    _ => 4,
                });
                let state = primary.map_or("idle", state);
                let agent = records
                    .iter()
                    .find(|r| r.id.is_none())
                    .and_then(|r| r.app.as_deref())
                    .and_then(harness);
                // A nested record can just be a step. Only identify a child
                // that names its own known harness, never its free-form title.
                let workers: Vec<_> = records
                    .iter()
                    .filter(|r| r.id.is_some())
                    .filter_map(|r| {
                        let agent = harness(r.app.as_deref()?)?;
                        Some(Worker {
                            run: r
                                .id
                                .as_ref()
                                .filter(|run| !run.is_empty())
                                .map(|run| digest((&id, &ws.server_generation, run, &r.app))),
                            name: agent.into(),
                            harness: Some(agent.into()),
                            state: self::state(r).into(),
                            model: None,
                        })
                    })
                    .collect();
                let revision = digest((
                    &id,
                    &ws.server_generation,
                    agent,
                    state,
                    primary.and_then(|r| r.kind.as_deref()),
                    workers
                        .iter()
                        .map(|w| (&w.run, &w.state))
                        .collect::<Vec<_>>(),
                ));
                let detail = match state {
                    "waiting" => match primary.and_then(|r| r.kind.as_deref()) {
                        Some("permission") => "Permission requested. Review in Compi.",
                        Some("question") => "Question waiting. Answer in Compi.",
                        Some("auth") => "Sign in through Compi.",
                        _ => "Waiting for input. Respond in Compi.",
                    },
                    "failed" => "A program reported an error in Compi.",
                    "working" => "A program reports work in progress.",
                    "finished" => "A program reported completion.",
                    _ if info.attached => "Attached terminal in Compi.",
                    _ => "Detached terminal in Compi.",
                };
                let project = page
                    .project
                    .as_ref()
                    .and_then(|p| basename(&p.root));
                let name = agent.unwrap_or("Terminal");
                items.push(Item {
                    id,
                    revision,
                    title: format!(
                        "{} · Session {} · Tab {} · Pane {pane}",
                        project.unwrap_or(name),
                        session + 1,
                        tab + 1
                    ),
                    source: "Compi".into(),
                    harness: name.into(),
                    model: None,
                    project: project.map(str::to_owned),
                    state: state.into(),
                    detail: detail.into(),
                    // v50 has no observation timestamp for OSC 7501. A
                    // terminal's creation time is not a turn's update time.
                    updated_ms: 0,
                    workers,
                    evidence: Evidence::status(state),
                    action: None,
                    choices: Vec::new(),
                });
            });
        }
    }
}

fn state(record: &Record) -> &'static str {
    match record.state.as_str() {
        "blocked" => "waiting",
        "error" => "failed",
        "working" => "working",
        "done" => "finished",
        "idle" => "idle",
        _ => "unknown",
    }
}
