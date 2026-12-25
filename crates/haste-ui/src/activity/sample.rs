//! In-memory data only for `snap`, Preview and the headless input tests.
use super::*;
use daemon::inventory::{Agent, App, Process, ProcessId, Terminal, Window};
use feed::Worker;

impl Workspace {
    pub(crate) fn sample(&mut self, machines: bool) {
        let item =
            |id: &str, title: &str, harness: &str, project: &str, state: &str, detail: &str| Item {
                id: id.into(),
                revision: "v1".into(),
                title: title.into(),
                source: if harness == "Haste" { "Haste" } else { "Compi" }.into(),
                harness: harness.into(),
                model: None,
                project: (!project.is_empty()).then(|| project.to_owned()),
                state: state.into(),
                detail: detail.into(),
                updated_ms: haste_core::storage::now_unix_ms() - 120_000,
                workers: vec![],
                action: None,
                choices: vec![],
            };
        let mut question = item(
            "split",
            "Restore split panes",
            "OMP",
            "Compi",
            "waiting",
            "Restore the previous working folder for each pane, too?",
        );
        question.action = Some("answer".into());
        question.choices = vec!["Layout only".into(), "Layout and folder".into()];
        question.model = Some("GPT-6.3 Astra".into());
        question.workers = ["Layout", "Persistence", "Regression tests"]
            .into_iter()
            .map(|name| Worker {
                run: None,
                name: name.into(),
                model: Some("GPT-6.3 Astra".into()),
                state: if name == "Regression tests" {
                    "working"
                } else {
                    "finished"
                }
                .into(),
            })
            .collect();
        let mut idle = item(
            "idle",
            "Voice shortcuts",
            "OMP",
            "Haste",
            "idle",
            "Available for a follow-up in this live session.",
        );
        idle.action = Some("follow_up".into());
        self.machines = machines;
        self.update(Ok(Feed {
            machine: "local".into(),
            sources: vec!["Compi".into(), "Haste".into()],
            unavailable: vec![],
            items: vec![
                question,
                item(
                    "reconnect",
                    "Fix reconnects",
                    "Claude Code",
                    "Compi",
                    "working",
                    "Editing",
                ),
                item(
                    "search",
                    "Search index",
                    "OpenCode",
                    "Mimir",
                    "working",
                    "Rebuilding",
                ),
                item(
                    "tests",
                    "Check audio routing",
                    "OMP",
                    "Haste",
                    "working",
                    "Running tests",
                ),
                item(
                    "task",
                    "Desktop task",
                    "Haste",
                    "",
                    "finished",
                    "Haste reported completion.",
                ),
                item(
                    "review",
                    "Review sign-in flow",
                    "OMP",
                    "Compi",
                    "cancelled",
                    "Stopped by the user.",
                ),
                idle,
            ],
        }));
        let process = |pid| ProcessId {
            boot: Default::default(),
            pid,
            started_us: 1,
        };
        self.local = Some(Ok(Local::from(&Inventory {
            apps: ["Compi", "Haste", "Terminal"]
                .into_iter()
                .enumerate()
                .map(|(index, name)| App {
                    name: name.into(),
                    process: process(200 + index as u32),
                    frontmost: index == 0,
                })
                .collect(),
            windows: vec![Window {
                process: process(200),
                id: 12,
                display: 1,
            }],
            processes: vec![Process {
                id: process(202),
                executable: "Terminal".into(),
            }],
            terminals: vec![
                Terminal::Host {
                    process: process(202),
                },
                Terminal::TmuxPane {
                    server: process(203),
                    session: 1,
                    window: 2,
                    pane: 3,
                    attached: false,
                },
            ],
            agents: vec![
                Agent {
                    process: process(204),
                    name: "OMP",
                },
                Agent {
                    process: process(205),
                    name: "Claude Code",
                },
            ],
        })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{view, UiActions, WINDOW_MIN_SIZE, WINDOW_SIZE as SIZE};
    use rune::{Env, Runtime};
    use std::sync::{mpsc, Arc};

    fn desktop() -> (SettingsState, mpsc::Receiver<UiAction>) {
        let (send, received) = mpsc::channel();
        let mut state = SettingsState::new(
            Default::default(),
            vec![],
            UiActions {
                dispatch: Arc::new(move |event| send.send(event).unwrap()),
            },
        );
        state.preview = false;
        state.settings.first_run_complete = true;
        state.tab = Tab::Activity;
        state.workspace.sample(false);
        (state, received)
    }

    #[test]
    fn home_pages_to_the_exact_session_and_never_replies_on_open() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Home);
        state.preview = true;
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        state.mercury.commands = Some(tx);
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("home-talk");
        assert!(matches!(
            commands.try_recv(),
            Ok(haste_core::session::SessionCommand::StartListening { command: true })
        ));
        assert!(rt
            .find_all_by_role("button", "Open Voice shortcuts in Activity")
            .is_empty());
        rt.click("card-1");
        rt.settle_all();
        rt.frame(0.0);
        rt.click_by_role("button", "Open Fix reconnects in Activity");
        assert_eq!(rt.state.tab, Tab::Activity);
        assert_eq!(rt.state.workspace.id(), Some("reconnect"));
        rt.click("Machines");
        assert!(rt.state.workspace.machines);
        rt.click("Activity");
        assert_eq!(rt.state.workspace.id(), Some("reconnect"));
        assert!(received.try_recv().is_err());
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn changed_question_needs_review_and_unknown_outcome_is_not_retried() {
        let (state, received) = desktop();
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.update(|s, _| {
            let mut next = s.workspace.snapshot().unwrap().clone();
            next.items[0].revision = "v2".into();
            next.items[0].choices[0] = "Restore nothing".into();
            s.workspace.update(Ok(next));
        });
        rt.frame(0.0);
        assert!(rt
            .find_all_by_role("button", "Send answer: Layout only")
            .is_empty());
        rt.try_click_by_role("button", "Review updated actions")
            .unwrap();
        rt.try_click_by_role("button", "Send answer: Restore nothing")
            .unwrap();
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, revision, action, text })
            if id == "split" && revision == "v2" && action == "answer" && text == "Restore nothing")
        );
        rt.state.respond("split", "v2", Some("Restore nothing"));
        rt.state.workspace.finish(
            "split".into(),
            "v2".into(),
            Err("unknown: lost reply".into()),
        );
        rt.frame(0.0);
        assert!(rt
            .find_all_by_role("button", "Send answer: Restore nothing")
            .is_empty());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn follow_up_is_bound_to_the_idle_session_and_explicit_send() {
        let (mut state, received) = desktop();
        let mut rt = Runtime::with_text(
            {
                state.navigate(Tab::Machines);
                state.workspace.select(Some("idle".into()));
                state
            },
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.update(|s, _| {
            s.workspace
                .drafts
                .insert("idle".into(), TextEdit::new("Try it again"));
        });
        rt.frame(0.0);
        assert!(received.try_recv().is_err());
        rt.try_click_by_role("button", "Send follow-up").unwrap();
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, revision, action, text })
            if id == "idle" && revision == "v1" && action == "follow_up" && text == "Try it again")
        );
        rt.state
            .workspace
            .finish("idle".into(), "v1".into(), Ok("Accepted".into()));
        rt.frame(0.0);
        assert!(rt.find_all_by_role("button", "Send follow-up").is_empty());
    }

    #[test]
    fn disappearance_preserves_the_draft_without_selecting_another_live_session() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Machines);
        state.workspace.select(Some("idle".into()));
        state
            .workspace
            .drafts
            .insert("idle".into(), TextEdit::new("Check the mic"));
        let mut feed = state.workspace.snapshot().unwrap().clone();
        let original = feed.items.last_mut().unwrap();
        original.id = "another".into();
        state.workspace.update(Ok(feed));
        state.respond("idle", "v1", None);
        state.respond("another", "v1", None);
        assert!(received.try_recv().is_err());
        assert_eq!(state.workspace.drafts["idle"].text, "Check the mic");
        assert!(state.workspace.item().is_none());
    }
}
