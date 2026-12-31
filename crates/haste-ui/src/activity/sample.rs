//! In-memory data only for `snap` and the headless input tests.
use super::*;
use daemon::inventory::{Agent, App, Process, ProcessId, Terminal, Window};
use feed::{Evidence, FileActivity, Worker};
use haste_core::machines::{self, files, ssh::Host, terminal::Pane};

impl Workspace {
    pub(crate) fn sample_inventory(&mut self, case: &str) {
        use InventoryPage::*;
        let d = &mut self.machine;
        d.local_name = if cfg!(windows) {
            "This PC".into()
        } else {
            "MacBook Pro".into()
        };
        d.names.insert("desktop".into(), "Windows PC".into());
        d.names.insert("server".into(), "Ubuntu VPS".into());
        let windows = case.starts_with("windows");
        let ubuntu = case.starts_with("ubuntu");
        d.target = if windows {
            Some(Host::new("desktop", true).unwrap())
        } else if ubuntu {
            Some(Host::new("server", false).unwrap())
        } else {
            None
        };
        if case == "windows-offline" {
            d.data = Some(Err(
                "Work may still be running. Reconnect to check progress on this PC.".into(),
            ));
            return;
        }
        let mut data = d.data.take().unwrap().unwrap();
        data.name = d.name().into();
        data.description = if windows {
            "Windows 11 Pro · 64 GB · SSH: desktop"
        } else if ubuntu {
            "Ubuntu 24.04 LTS · 4 vCPU · 8 GB · SSH: server"
        } else if cfg!(windows) {
            "Windows"
        } else {
            "macOS · Apple M4 Pro · 48 GB"
        }
        .into();
        data.displays = vec![
            "Built-in display · 3024 × 1964".into(),
            "Studio Display · 5120 × 2880".into(),
        ];
        data.system = haste_core::machines::System {
            cpu: Some(36),
            memory: Some(59),
            disk: Some(43),
            services: ["mimir", "postgresql", "nginx", "sshd"]
                .map(String::from)
                .into(),
            processes: ["bash", "tmux", "nginx", "postgres", "opencode"]
                .map(String::from)
                .into(),
            network: vec!["eth0".into(), "tailscale0".into()],
        };
        if windows || ubuntu {
            data.apps.clear();
            data.terminals.clear();
            data.panes.clear();
            data.displays.clear();
            let feed = self.feed.as_ref().unwrap().as_ref().unwrap();
            let mut task = feed
                .items
                .iter()
                .find(|item| item.id == "tests")
                .unwrap()
                .clone();
            task.id = "remote-job".into();
            task.action = None;
            if windows {
                task.title = "Build the Windows installer".into();
                task.workers.truncate(2);
                task.workers[0].name = "Package the app".into();
                task.workers[1].name = "Check the installer".into();
                task.workers[1].state = "working".into();
                data.apps = [
                    "Explorer",
                    "VS Code",
                    "Windows Terminal",
                    "Brave",
                    "Obsidian",
                    "Spotify",
                    "Haste",
                ]
                .into_iter()
                .map(|name| machine::Application {
                    name: name.into(),
                    icon: None,
                    process: None,
                    windows: vec![],
                    frontmost: false,
                })
                .collect();
                data.displays = vec!["Studio monitor".into(), "Side monitor".into()];
                data.agents = vec!["OpenCode".into()];
                data.terminals = vec![
                    ("Windows Terminal".into(), "Host".into()),
                    ("PowerShell".into(), "Shell".into()),
                ];
            } else {
                task.title = "Rebuild the search index".into();
                task.project = Some("Mimir".into());
                task.harness = "OpenCode".into();
                task.model = None;
                task.workers.clear();
                data.agents = vec!["OpenCode".into()];
            }
            data.sessions = vec![task];
        } else {
            data.playback = Some(machines::Playback {
                player: "Spotify".into(),
                title: "Midnight City".into(),
                artist: "M83".into(),
                playing: true,
                volume: Some(58),
            });
        }
        #[cfg(target_os = "macos")]
        for app in &mut data.apps {
            app.icon = machine::known_icon(&app.name, &[]);
        }
        d.page = match case {
            "apps" => {
                d.expanded = Some(data.apps[0].process.unwrap().to_string());
                Apps
            }
            "files" => {
                d.query = TextEdit::new("release");
                let hits = [
                    "Haste/docs/release-runbook.md",
                    "Haste/docs/Release notes.md",
                    "Compi/tools/release",
                    "Compi/workflows/release.yml",
                    "Mimir/docs/Release checklist.pdf",
                ]
                .iter()
                .enumerate()
                .map(|(idx, &path)| files::Hit {
                    path: path.into(),
                    relative: path.into(),
                    folder: idx == 2,
                    modified: 1798300000 - idx as u64 * 86400,
                })
                .collect();
                d.files = Some((
                    "release".into(),
                    Some(Ok(files::Results {
                        hits,
                        partial: false,
                    })),
                ));
                Files
            }
            "terminals" | "windows-terminal" | "ubuntu-terminals" | "ubuntu-pane" => Terminals,
            "windows-agents" | "agents" => {
                d.expanded = Some(if windows { "remote-job" } else { "tests" }.into());
                Agents
            }
            "ubuntu-system" => System,
            _ => Overview,
        };
        if ubuntu || d.page == Terminals {
            #[cfg(target_os = "macos")]
            if windows {
                data.compi_icon = machine::known_icon("Compi", &[]);
            }
            let (app, session, window, shell, content) = if ubuntu {
                ("tmux","mimir","Window 1 · Index","bash","dev@ubuntu:~/mimir$ mimir index --rebuild\n14:32:01  INFO  Opened local workspace\n14:32:01  INFO  Scanning files in ./src\n14:32:02  INFO  Found 1,248 documents\n14:32:03  INFO  Rebuilding search index\n14:32:05  INFO  Processed 400 documents")
            } else if windows {
                ("Compi","Haste","Installer","PowerShell","PS C:\\Projects\\Haste> .\\build.ps1 -Target installer\n   Compiling haste-cli v0.3.0\n    Finished release profile in 42.1s\n\n[1/3] Stage desktop files       done\n[2/3] Create installer          done\n[3/3] Check installer           running")
            } else {
                ("Compi","Haste","Tests","zsh","~/Haste main > cargo test -p haste-core voice::\n    Finished test profile in 0.84s\n     Running unittests src/lib.rs\nrunning 18 tests\ntest voice::tests::preserves_short_pauses ... ok\ntest voice::tests::ignores_silence ......... ok")
            };
            let pane = Pane {
                app: app.into(),
                session: session.into(),
                window: window.into(),
                label: shell.into(),
                id: "one".into(),
                attached: true,
            };
            data.panes = vec![
                pane.clone(),
                Pane {
                    session: if ubuntu { "deploy" } else { "Compi" }.into(),
                    attached: false,
                    id: "two".into(),
                    ..pane.clone()
                },
                Pane {
                    session: if ubuntu { "backups" } else { "Mimir" }.into(),
                    attached: false,
                    id: "three".into(),
                    ..pane.clone()
                },
            ];
            if d.page == Terminals {
                d.expanded = Some(format!("{app}:{session}"));
                if case == "ubuntu-terminals" {
                    data.panes.push(Pane {
                        id: "four".into(),
                        label: "OpenCode".into(),
                        ..pane.clone()
                    });
                    data.panes.push(Pane {
                        id: "five".into(),
                        window: "Window 2 · Logs".into(),
                        label: "journalctl".into(),
                        ..pane
                    });
                } else {
                    d.preview = Some((pane, Some(Ok(content.into()))));
                }
            }
        }
        d.data = Some(Ok(data));
    }

    pub(crate) fn sample(&mut self, machines: bool, selection: &str) {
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
                evidence: None,
                action: None,
                choices: vec![],
            };
        let question = if selection == "haste:choice" {
            let mut question = item(
                "haste:choice",
                "Restore split panes",
                "Haste",
                "Compi",
                "waiting",
                "Which folder should reopen in each pane?",
            );
            question.action = Some("answer".into());
            question.revision = "4-choice".into();
            question.choices = vec!["Project folder".into(), "Last working folder".into()];
            question
        } else if selection == "split" {
            let mut question = item(
                "split",
                "Restore split panes",
                "OMP",
                "Compi",
                "waiting",
                "Restore each pane’s working folder too?\nThe split layout is ready. All 42 layout tests passed.",
            );
            question.action = Some("answer".into());
            question.choices = vec![
                "Layout only\nOpen every pane in the project folder.".into(),
                "Layout and folders\nReopen each pane where you left it.".into(),
            ];
            question.model = Some("GPT-6.3 Astra".into());
            question
        } else {
            let mut plan = item(
                "haste:plan",
                "Restore split panes",
                "Haste",
                "Compi",
                "waiting",
                "Plan: Restore the layout when Compi reopens?\nI’ll update the workspace in Compi and test it locally. Nothing will be pushed.\nSave the size and folder of each pane when Compi closes.\nReopen the same layout. If a folder is missing, use the project folder.\nTest reopening with two and three panes.",
            );
            plan.action = Some("answer".into());
            plan.choices = vec!["No, cancel".into(), "Yes, run plan".into()];
            plan
        };
        let workers = || {
            [
                ("Shortcut bindings", "OMP", "GPT-6.3 Astra", "finished"),
                ("Menu commands", "Claude Code", "Opus 4.6", "finished"),
                ("Regression tests", "OpenCode", "Kimi K2.5", "working"),
            ]
            .into_iter()
            .map(|(name, harness, model, state)| Worker {
                run: None,
                name: name.into(),
                harness: Some(harness.into()),
                model: Some(model.into()),
                state: state.into(),
            })
            .collect()
        };
        let report = |steps: &[&str], passed, failed| {
            Some(Evidence {
                steps: steps.iter().map(|s| (*s).to_owned()).collect(),
                passed,
                failed,
                changes: None,
                files: vec![],
                more_files: false,
                artifact: None,
            })
        };
        let now = haste_core::storage::now_unix_ms();
        let mut tabs = item(
            "haste:tabs",
            "Close duplicate tabs",
            "Haste",
            "Brave",
            "waiting",
            "Close these four tabs?\nEach has another copy open in Brave. The active tab stays open.\nSign in to GitHub  ·  github.com\nLinear  ·  Inbox  ·  linear.app\nCompi  ·  Pull requests  ·  github.com\nHaste  ·  Getting started  ·  haste.dev",
        );
        tabs.action = Some("answer".into());
        tabs.choices = vec!["Deny".into(), "Approve".into()];
        tabs.updated_ms = now - 300_000;
        let mut tests = item(
            "tests",
            "Voice shortcuts",
            "Claude Code",
            "Haste",
            "working",
            "Running regression tests\nBranch: fix/voice-shortcuts",
        );
        tests.model = Some("Opus 4.6".into());
        tests.updated_ms = now - 272_000;
        tests.workers = workers();
        tests.evidence = Some(Evidence {
            steps: ["Plan", "Edit", "Test"].map(String::from).into(),
            passed: Some(18),
            failed: None,
            changes: Some(feed::Changes {
                files: 2,
                added: 39,
                removed: 12,
            }),
            files: vec![
                FileActivity {
                    name: "hotkey.rs".into(),
                    edited: true,
                    added: Some(25),
                    removed: Some(8),
                },
                FileActivity {
                    name: "VoiceShortcuts.swift".into(),
                    edited: true,
                    added: Some(14),
                    removed: Some(4),
                },
                FileActivity {
                    name: "Cargo.toml".into(),
                    edited: false,
                    added: None,
                    removed: None,
                },
                FileActivity {
                    name: "shortcuts.json".into(),
                    edited: false,
                    added: None,
                    removed: None,
                },
            ],
            more_files: false,
            artifact: None,
        });
        let mut reconnect = item(
            "omp:reconnect",
            "Fix reconnects",
            "OMP",
            "Compi",
            "working",
            "Editing retry logic\nReconnect the terminal when the Mac wakes from sleep.",
        );
        reconnect.source = "OMP".into();
        reconnect.model = Some("GPT-6.3 Astra".into());
        reconnect.updated_ms = now - 428_000;
        reconnect.evidence = report(
            &[
                "session.rs\nPreserved the session ID across sleep",
                "connection.rs\nRetrying after the network comes back online",
                "Edit",
            ],
            None,
            None,
        );
        reconnect.action = Some("stop".into());
        let mut items = vec![question, tabs, tests, reconnect];
        if selection == "search" {
            let mut search = item(
                "search",
                "Rebuild the search index",
                "OpenCode",
                "Mimir",
                "working",
                "Indexing files",
            );
            search.model = Some("Kimi K2.5".into());
            search.updated_ms = now - 540_000;
            search.evidence = report(&["Indexing"], None, None);
            items.push(search);
        }
        let mut paused = item(
            "haste:pause",
            "Command",
            "Haste",
            "",
            "finished",
            "Completed · Mac",
        );
        paused.updated_ms = now - 1_080_000;
        self.links.insert(paused.id.clone(), "paused".into());
        let mut review = item(
            "review",
            "Review sign-in flow",
            "OMP",
            "Compi",
            "finished",
            "Turn ended\nBranch: fix/restore-workspace",
        );
        review.model = Some("GPT-6.3 Astra".into());
        review.updated_ms = now - 840_000;
        review.action = Some("follow_up".into());
        review.workers = vec![
            Worker {
                run: None,
                name: "Session restore".into(),
                harness: Some("OMP".into()),
                model: Some("GPT-6.3 Astra".into()),
                state: "finished".into(),
            },
            Worker {
                run: None,
                name: "Regression tests".into(),
                harness: Some("Claude Code".into()),
                model: Some("Opus 4.6".into()),
                state: "finished".into(),
            },
        ];
        review.evidence = Some(Evidence {
            steps: ["Plan", "Build", "Test", "Done"].map(String::from).into(),
            passed: Some(42),
            changes: Some(feed::Changes {
                files: 2,
                added: 26,
                removed: 12,
            }),
            failed: Some(0),
            files: vec![
                FileActivity {
                    name: "sign_in.rs".into(),
                    edited: true,
                    added: Some(17),
                    removed: Some(9),
                },
                FileActivity {
                    name: "workspace.rs".into(),
                    edited: true,
                    added: Some(9),
                    removed: Some(3),
                },
            ],
            more_files: false,
            artifact: Some("https://github.com/example/compi/pull/482".into()),
        });
        let mut expired = item(
            "haste:expired",
            "Last changes",
            "Haste",
            "",
            "unknown",
            "This request expired. There’s no longer a question to answer.",
        );
        expired.updated_ms = now - 3_600_000;
        let mut idle = item(
            "idle",
            "Voice shortcuts",
            "OMP",
            "Haste",
            "idle",
            "Available for a follow-up in this live session.",
        );
        idle.action = Some("follow_up".into());
        items.extend([review, paused, expired, idle]);
        self.machines = machines;
        self.update(Ok(Feed {
            machine: "local".into(),
            sources: vec!["Compi".into(), "Haste".into()],
            unavailable: vec![],
            history: vec![],
            items,
        }));
        if !machines && selection == "review" {
            self.select(Some(selection.into()));
            self.answer = Some(Answer {
                turn: result_key(self.item().unwrap()),
                text: Some(
                    "Signing in now reopens your last workspace. If that folder is gone, Compi opens the project picker instead.\n\nI tested both paths locally. I haven’t checked sign-in on a second computer."
                        .into(),
                ),
            });
        }
        let process = |pid| ProcessId {
            boot: Default::default(),
            pid,
            started_us: 1,
        };
        self.machine.data = Some(Ok(Computer::local(&Inventory {
            apps: [
                "Compi", "Brave", "Terminal", "Notes", "Obsidian", "Xcode", "Haste", "Spotify",
            ]
            .into_iter()
            .enumerate()
            .map(|(index, name)| App {
                name: name.into(),
                process: process(200 + index as u32),
                frontmost: index == 0,
            })
            .collect(),
            windows: vec![
                Window {
                    process: process(200),
                    id: 12,
                    display: 1,
                },
                Window {
                    process: process(200),
                    id: 13,
                    display: 2,
                },
            ],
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
                    child: process(206),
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
        self.machine.data.as_mut().unwrap().as_mut().unwrap().panes = vec![
            Pane {
                app: "tmux".into(),
                session: "Deploy".into(),
                window: "Window 2".into(),
                label: "Pane 3".into(),
                id: "deploy".into(),
                attached: false,
            },
            Pane {
                app: "Compi".into(),
                session: "Haste".into(),
                window: "Tab 1".into(),
                label: "Pane 1".into(),
                id: "haste".into(),
                attached: true,
            },
        ];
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
        state.workspace.sample(false, "split");
        (state, received)
    }

    #[cfg(windows)]
    #[test]
    fn machines_opens_devices_without_enabling_sharing_until_requested() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Machines);
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        rt.click("iPhone sharing");
        rt.frame(0.);
        assert_eq!(rt.state.tab, Tab::Devices);
        assert!(received.try_recv().is_err());
        rt.click("Share this PC");
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::Remote(haste_core::remote::Control::Enable))
        ));
    }

    #[test]
    fn activity_opens_on_an_answerable_task_and_keeps_it_when_another_moves_ahead() {
        let (mut state, received) = desktop();
        let mut feed = state.workspace.snapshot().unwrap().clone();
        feed.items[0].action = None;
        state.workspace = Workspace::default();
        state.workspace.update(Ok(feed.clone()));
        assert_eq!(state.workspace.id(), Some("haste:tabs"));
        feed.items[0].action = Some("answer".into());
        state.workspace.update(Ok(feed));
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        assert!(rt.find("work-split").is_some());
        assert_eq!(rt.state.workspace.id(), Some("haste:tabs"));
        assert_eq!(rt.find_all_by_role("button", "Approve").len(), 1);
        assert_eq!(rt.find_all_by_role("button", "Deny").len(), 1);
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn navigating_searching_and_collapsing_never_retargets_a_task() {
        let (state, received) = desktop();
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("work-omp:reconnect");
        rt.click("toggle-sidebar");
        rt.click("Machines");
        assert!(rt.state.workspace.machines);
        rt.click("Activity");
        rt.click("Search activity");
        rt.update(|s, _| s.workspace.search = Some(TextEdit::new("OPUS")));
        rt.frame(0.0);
        assert!(rt.find("work-tests").is_some());
        assert!(rt.find("work-omp:reconnect").is_none());
        rt.click("Filter activity");
        rt.click_by_role("button", "Results");
        rt.frame(0.0);
        assert!(rt.find("work-tests").is_none());
        assert_eq!(rt.state.workspace.id(), Some("omp:reconnect"));
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn machine_search_is_local_to_one_category_and_cannot_redirect_a_reply() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Machines);
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("inventory-Terminals");
        rt.update(|s, _| s.workspace.machine.query = TextEdit::new("DETACHED"));
        rt.frame(0.0);
        assert!(rt.find("terminal-deploy").is_some());
        assert!(rt.find("terminal-haste").is_none());
        rt.click("inventory-Agents");
        rt.frame(0.0);
        assert!(rt.find("Agents-0").is_some());
        rt.update(|s, _| s.workspace.machine.query = TextEdit::new("Available for a follow-up"));
        rt.frame(0.0);
        rt.click("work-idle");
        assert_eq!(rt.state.workspace.id(), Some("idle"));
        rt.click("this-mac");
        rt.frame(0.0);
        assert_eq!(rt.state.workspace.id(), None);
        assert!(rt.find("work-idle").is_some());
        rt.click("inventory-Overview");
        rt.frame(0.);
        rt.click("mac-activity");
        assert_eq!(rt.state.tab, Tab::Activity);
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn offline_machine_drops_the_screen_and_never_starts_a_mac_command() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Machines);
        state.settings.machine_hosts.insert("server".into(), false);
        state.workspace.sample_inventory("ubuntu-pane");
        state.workspace.machine.review = Some("Show system status".into());
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        state.mercury.commands = Some(tx);
        state.sync_machine_voice(true);
        #[cfg(windows)]
        assert!(commands.try_recv().is_err());
        #[cfg(target_os = "macos")]
        assert!(matches!(
            commands.try_recv(),
            Ok(haste_core::session::SessionCommand::MachineTarget(true))
        ));
        state.workspace.machine.accept(Err("Offline".into()));
        assert!(state.workspace.machine.preview.is_none());
        assert!(state.workspace.machine.review.is_none());
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        assert!(rt.find("inventory-Terminals").is_none());
        assert_eq!(rt.find_all_by_role("button", "Reconnect").len(), 1);
        assert!(rt.find_all_by_role("button", "Click to speak").is_empty());
        assert!(rt.state.remote_machine());
        rt.update(|s, _| s.workspace.visible = true);
        rt.click_by_role("button", "Reconnect");
        assert!(
            matches!(received.try_recv(),Ok(UiAction::Machine(MachineRequest::Watch{host:Some(host),..})) if host.alias=="server")
        );
        assert!(!matches!(
            commands.try_recv(),
            Ok(haste_core::session::SessionCommand::StartListening { .. })
        ));
    }

    #[test]
    fn remote_review_can_only_refresh_the_selected_host() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Machines);
        state.workspace.sample_inventory("ubuntu");
        state.workspace.machine.review = Some("Show system status.".into());
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        rt.click_by_role("button", "Refresh System");
        assert_eq!(rt.state.workspace.machine.page, InventoryPage::System);
        assert!(rt.state.workspace.machine.review.is_none());
        assert_eq!(
            rt.state.workspace.machine.target.as_ref().unwrap().alias,
            "server"
        );
        rt.update(|s, _| s.workspace.machine.review = Some("Start the build".into()));
        rt.frame(0.);
        assert!(rt.find_all_by_role("button", "Refresh System").is_empty());
        rt.click_by_role("button", "Discard");
        assert!(rt.state.workspace.machine.review.is_none());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn terminal_preview_requires_explicit_selection_and_cannot_follow_a_machine_change() {
        let (mut state, received) = desktop();
        state.navigate(Tab::Machines);
        state.workspace.visible = true;
        let _closed = state.workspace.inventory.start();
        state.workspace.machine.page = InventoryPage::Terminals;
        state.settings.machine_hosts.insert("server".into(), false);
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        rt.click("terminal-deploy");
        rt.frame(0.);
        assert!(received.try_recv().is_err());
        rt.click_by_role("button", "Preview");
        let Ok(UiAction::Machine(MachineRequest::Capture {
            host: None,
            pane,
            epoch,
            ..
        })) = received.try_recv()
        else {
            panic!("expected local preview")
        };
        assert_eq!(pane.id, "deploy");
        rt.frame(0.);
        rt.click("host-server");
        assert!(rt.state.workspace.machine.preview.is_none());
        assert!(!rt.state.workspace.inventory.current(epoch));
        assert!(
            matches!(received.try_recv(),Ok(UiAction::Machine(MachineRequest::Watch{host:Some(host),..})) if host.alias=="server")
        );
    }

    fn pause_entry() -> haste_core::storage::HistoryEntry {
        haste_core::storage::HistoryEntry {
            id: "paused".into(),
            timestamp_unix_ms: haste_core::storage::now_unix_ms(),
            transcript: "Pause Spotify".into(),
            target_window: String::new(),
            model: String::new(),
            status: "done".into(),
            summary: "Spotify is paused.".into(),
            duration_ms: 350,
            first_action_ms: Some(120),
            steps: vec!["Send playback or speaker command".into()],
            artifacts: Default::default(),
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn home_dictation_temporarily_replaces_a_decision_without_answering_it() {
        let (mut state, received) = desktop();
        state.tab = Tab::Home;
        state.speech_model.installed = true;
        state.speech_checking = false;
        state.snapshot_voice_ready();
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        assert!(rt.find("home-review").is_some());
        assert!(rt.find("choice-1").is_none());
        rt.update(|s, _| {
            s.mercury.recording = Some(crate::settings::home::Recording {
                locked: false,
                command: false,
            });
            s.mercury.feedback = Some(crate::pill::companion::Feedback {
                revision: 1,
                body: "Private words ".repeat(80),
                partial: true,
                completion: false,
                deadline: None,
                usage: false,
                copied: None,
            });
        });
        rt.frame(0.0);
        assert!(rt.find("live-dictation").is_some());
        assert!(rt.find("send-answer").is_none());
        assert!(rt.find("home-review").is_none());
        rt.update(|s, _| s.settings.pill.listening = haste_core::storage::ListeningStyle::Matrix);
        rt.frame(0.0);
        assert!(rt.find("live-dictation").is_none());
        rt.update(|s, _| {
            s.mercury.recording = None;
            s.mercury.feedback = None;
        });
        rt.frame(0.0);
        assert!(received.try_recv().is_err());
        assert!(rt.state.dictated.is_empty());
        rt.click("home-review");
        assert_eq!(rt.state.tab, Tab::Activity);
        assert_eq!(rt.state.workspace.id(), Some("split"));
        rt.update(|_, tx| tx.scroll_into_view_in("detail-split", "choice-1"));
        rt.frame(0.0);
        rt.click("choice-1");
        assert!(received.try_recv().is_err());
        rt.update(|_, tx| tx.scroll_into_view_in("detail-split", "send-answer"));
        rt.click_by_role("button", "Send answer");
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, revision, text, .. })
            if id == "split" && revision == "v1" && text == "Layout and folders\nReopen each pane where you left it.")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reviewing_a_plan_from_home_does_not_run_it() {
        let (mut state, received) = desktop();
        state.workspace.sample(false, "haste:plan");
        state.tab = Tab::Home;
        state.speech_model.installed = true;
        state.speech_checking = false;
        state.snapshot_voice_ready();
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("home-review");
        rt.set_viewport(WINDOW_MIN_SIZE, 1.0);
        rt.frame(0.0);
        assert_eq!(rt.state.tab, Tab::Activity);
        assert_eq!(rt.state.workspace.id(), Some("haste:plan"));
        assert!(received.try_recv().is_err());
        rt.update(|_, tx| tx.scroll_into_view_in("detail-haste:plan", "decision-1"));
        rt.click_by_role("button", "Accept");
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::Respond { id, revision, action, text })
                if id == "haste:plan" && revision == "v1" && action == "answer" && text == "Yes, run plan"
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn home_tracks_the_dispatched_receipt_without_redirecting_or_stopping_other_tasks() {
        let (mut state, received) = desktop();
        state.tab = Tab::Home;
        state.workspace.focus_home(Some("omp:reconnect".into()), 8);
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        rt.click("request-stop");
        rt.click("close-task");
        assert!(!rt.state.workspace.focused_task());
        assert_eq!(rt.state.workspace.id(), Some("split"));
        assert!(received.try_recv().is_err());
        rt.update(|s, _| s.workspace.focus_home(Some("omp:reconnect".into()), 8));
        rt.frame(0.);
        rt.click("new-task");
        assert!(rt.state.mercury.task.is_some());
        assert!(received.try_recv().is_err());
        rt.click("home-cancel");
        rt.update(|s, _| s.workspace.focus_home(Some("omp:reconnect".into()), 8));
        rt.frame(0.);
        rt.click("request-stop");
        rt.click("confirm-stop");
        assert!(matches!(received.try_recv(),
            Ok(UiAction::Respond { id, revision, action, .. })
            if id == "omp:reconnect" && revision == "v1" && action == "stop"));
        rt.click("view-activity");
        assert_eq!(rt.state.tab, Tab::Activity);
        assert_eq!(rt.state.workspace.id(), Some("omp:reconnect"));
        assert!(received.try_recv().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn home_distinguishes_plan_decisions_from_questions_and_preserves_wire_answers() {
        let (mut state, received) = desktop();
        state.tab = Tab::Home;
        state.workspace.sample(false, "haste:plan");
        state.workspace.focus_home(Some("haste:plan".into()), 3);
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.);
        rt.click_by_role("button", "Decline");
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, text, .. })
            if id == "haste:plan" && text == "No, cancel")
        );
        rt.update(|s, _| {
            s.workspace.finish(
                "haste:plan".into(),
                "v1".into(),
                Ok("Decision sent.".into()),
            );
            let mut feed = s.workspace.snapshot().unwrap().clone();
            let item = &mut feed.items[0];
            item.revision = "4-choice".into();
            item.detail = "Which folders?".into();
            item.choices = vec!["Project folder".into(), "Last folder".into()];
            s.workspace.update(Ok(feed));
        });
        rt.frame(0.);
        assert!(rt.find("decision-1").is_none());
        rt.click_by_role("button", "Review updated actions");
        rt.click("choice-1");
        assert!(received.try_recv().is_err());
        rt.click("send-answer");
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, revision, text, .. })
            if id == "haste:plan" && revision == "4-choice" && text == "Last folder")
        );
    }

    #[test]
    fn resume_needs_the_verified_local_player_and_does_not_repeat() {
        let (mut state, received) = desktop();
        state.workspace.select(Some("haste:pause".into()));
        state.history.push(pause_entry());
        let mut rt = Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        assert!(rt.find("milestones").is_none());
        rt.click_by_role("button", "Resume");
        assert!(
            matches!(received.try_recv(), Ok(UiAction::ResumePlayback { id, player: "Spotify" }) if id == "haste:pause")
        );
        rt.frame(0.0);
        assert!(rt.find_all_by_role("button", "Resume").is_empty());
        rt.update(|s, _| {
            s.workspace.playback.clear();
            s.history[0].steps.clear();
        });
        rt.frame(0.0);
        assert!(rt.find_all_by_role("button", "Resume").is_empty());
        rt.update(|s, _| {
            s.workspace.sample(false, "search");
            s.workspace.select(Some("search".into()));
        });
        rt.frame(0.0);
        assert!(rt.find("milestones").is_none());
        assert!(rt.find("request-stop").is_none());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn remove_only_presented_results_without_touching_live_work_or_history() {
        let (mut state, received) = desktop();
        state.history.push(pause_entry());
        let mut feed = state.workspace.snapshot().unwrap().clone();
        let failed = feed.items.iter_mut().find(|i| i.id == "review").unwrap();
        failed.state = "failed".into();
        let old_key = result_key(failed);
        failed.revision = "newer".into();
        state.workspace.update(Ok(feed));
        assert_eq!(state.workspace.attention(), 2);
        state.workspace.select(Some("review".into()));
        state.dismiss_activity(&[old_key], false);
        assert!(state.workspace.item().is_some());
        assert!(received.try_recv().is_err());
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("clear-results");
        let Ok(UiAction::DismissActivity(keys)) = received.try_recv() else {
            panic!("Expected a shared dismissal");
        };
        let items = &rt.state.workspace.snapshot().unwrap().items;
        for item in items {
            assert_eq!(
                keys.contains(&result_key(item)),
                matches!(item.id.as_str(), "review" | "haste:pause" | "haste:expired")
            );
        }
        assert_eq!(rt.state.history[0].summary, "Spotify is paused.");
        assert_eq!(rt.state.workspace.id(), Some("split"));
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn dismissing_a_live_revision_does_not_stop_or_answer_it() {
        let (state, received) = desktop();
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        for id in ["haste:tabs", "omp:reconnect"] {
            rt.frame(0.0);
            rt.click(&format!("work-{id}"));
            rt.frame(0.0);
            let key = result_key(rt.state.workspace.item().unwrap());
            rt.click("dismiss-activity");
            assert!(
                matches!(received.try_recv(), Ok(UiAction::DismissActivity(keys)) if keys == [key])
            );
            assert!(received.try_recv().is_err());
            assert_eq!(rt.state.workspace.id(), Some("split"));
        }
    }

    #[test]
    fn changed_question_needs_review_and_unknown_outcome_is_not_retried() {
        let (mut state, received) = desktop();
        state.workspace.select(Some("split".into()));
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
        assert!(rt.find_all_by_role("button", "Send answer").is_empty());
        rt.try_click_by_role("button", "Review updated actions")
            .unwrap();
        rt.click("choice-0");
        assert!(received.try_recv().is_err());
        rt.click_by_role("button", "Send answer");
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, revision, action, text })
            if id == "split" && revision == "v2" && action == "answer" && text == "Restore nothing")
        );
        rt.state
            .respond("split", "v2", Reply::Answer("Restore nothing"));
        rt.state.workspace.finish(
            "split".into(),
            "v2".into(),
            Err("unknown: lost reply".into()),
        );
        rt.frame(0.0);
        assert!(rt.find_all_by_role("button", "Send answer").is_empty());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn stop_requires_confirmation_for_the_same_turn_and_is_not_replayed() {
        let (mut state, received) = desktop();
        state.workspace.select(Some("omp:reconnect".into()));
        state.respond("omp:reconnect", "v1", Reply::Stop);
        assert!(received.try_recv().is_err());
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("request-stop");
        assert!(received.try_recv().is_err());
        rt.update(|s, _| {
            let mut next = s.workspace.snapshot().unwrap().clone();
            let item = next
                .items
                .iter_mut()
                .find(|i| i.id == "omp:reconnect")
                .unwrap();
            item.revision = "v2".into();
            s.workspace.update(Ok(next));
            s.respond("omp:reconnect", "v1", Reply::Stop);
        });
        rt.frame(0.0);
        rt.click_by_role("button", "Review updated actions");
        rt.click("request-stop");
        rt.click_by_role("button", "Cancel");
        rt.state.respond("omp:reconnect", "v2", Reply::Stop);
        assert!(received.try_recv().is_err());
        rt.click("request-stop");
        rt.click("confirm-stop");
        assert!(
            matches!(received.try_recv(), Ok(UiAction::Respond { id, revision, action, text })
            if id == "omp:reconnect" && revision == "v2" && action == "stop" && text == "stop")
        );
        rt.state.request_stop("omp:reconnect", "v2");
        rt.state.respond("omp:reconnect", "v2", Reply::Stop);
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn answer_is_private_to_one_open_review_and_never_becomes_the_follow_up() {
        let (mut state, received) = desktop();
        state.workspace.visible = true;
        state.workspace.select(Some("review".into()));
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        let Ok(UiAction::ReadAnswer(old)) = received.try_recv() else {
            panic!("Expected an answer request for the mounted turn");
        };
        assert_eq!(old.id, "review");
        assert_eq!(old.revision, "v1");
        rt.click("work-tests");
        rt.frame(0.0);
        assert!(received.try_recv().is_err());
        rt.click("work-review");
        rt.frame(0.0);
        let Ok(UiAction::ReadAnswer(current)) = received.try_recv() else {
            panic!("Reopening the same turn must read it afresh");
        };
        rt.update(|s, _| {
            let w = &mut s.workspace;
            assert!(!w.receive_answer(old.epoch, Some("Late answer".into())));
            assert!(w.receive_answer(current.epoch, Some("Private finding".into())));
            assert!(!cards::Card::new(s, s.workspace.item().unwrap()).matches("private finding"));
        });
        rt.frame(0.0);
        assert!(rt.find("agent-answer").is_some());
        rt.click_by_role("button", "Follow up");
        rt.update(|s, _| {
            let edit = s.workspace.drafts.get_mut("review").unwrap();
            assert!(edit.text.is_empty());
            *edit = TextEdit::new("Check the other path");
        });
        rt.frame(0.0);
        rt.click_by_role("button", "Send follow-up");
        assert!(matches!(
            received.try_recv(),
            Ok(UiAction::Respond { id, revision, action, text })
                if id == "review" && revision == "v1" && action == "follow_up"
                    && text == "Check the other path"
        ));
        rt.update(|s, _| s.observe(false));
        assert!(rt.state.workspace.answer.is_none());
    }

    #[test]
    fn answer_requires_a_finished_thread_and_expires_on_change_or_disappearance() {
        let (mut state, received) = desktop();
        state.workspace.select(Some("review".into()));
        state.read_answer();
        assert!(received.try_recv().is_err());
        state.workspace.visible = true;
        let mut feed = state.workspace.snapshot().unwrap().clone();
        let index = feed.items.iter().position(|i| i.id == "review").unwrap();
        feed.items[index].updated_ms = 0;
        state.workspace.update(Ok(feed.clone()));
        state.read_answer();
        assert!(received.try_recv().is_err(), "A Compi pane is not a thread");

        let item = &mut feed.items[index];
        item.updated_ms = 100;
        item.source = "OMP".into();
        state.workspace.update(Ok(feed.clone()));
        state.read_answer();
        let Ok(UiAction::ReadAnswer(first)) = received.try_recv() else {
            panic!("Expected a read for the finished OMP turn");
        };
        assert!(state.workspace.receive_answer(first.epoch, Some("First".into())));
        feed.items[index].revision = "v2".into();
        state.workspace.update(Ok(feed.clone()));
        assert!(state.workspace.answer.is_none());
        state.read_answer();
        let Ok(UiAction::ReadAnswer(next)) = received.try_recv() else {
            panic!("Expected a fresh read for the new revision");
        };
        assert_eq!(next.revision, "v2");
        feed.items.remove(index);
        state.workspace.update(Ok(feed));
        assert!(!state.workspace.receive_answer(next.epoch, Some("Late".into())));
        assert!(state.workspace.answer.is_none());
    }

    #[test]
    fn untrusted_or_preview_artifacts_never_offer_a_browser_action() {
        let (mut state, _) = desktop();
        state.workspace.select(Some("review".into()));
        let mut rt = Runtime::with_text(
            state,
            view,
            SIZE,
            Env::default(),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        assert_eq!(rt.find_all_by_role("button", "Open PR").len(), 1);
        rt.update(|s, _| s.preview = true);
        rt.frame(0.0);
        assert!(rt.find_all_by_role("button", "Open PR").is_empty());
        rt.update(|s, _| {
            s.preview = false;
            let mut next = s.workspace.snapshot().unwrap().clone();
            let item = next.items.iter_mut().find(|i| i.id == "review").unwrap();
            item.evidence.as_mut().unwrap().artifact =
                Some("https://github.com.evil.test/org/repo/pull/1".into());
            s.workspace.update(Ok(next));
        });
        rt.frame(0.0);
        assert!(rt.find_all_by_role("button", "Open PR").is_empty());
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
        state.respond("idle", "v1", Reply::FollowUp);
        state.respond("another", "v1", Reply::FollowUp);
        assert!(received.try_recv().is_err());
        assert_eq!(state.workspace.drafts["idle"].text, "Check the mic");
        assert!(state.workspace.item().is_none());
    }
}
