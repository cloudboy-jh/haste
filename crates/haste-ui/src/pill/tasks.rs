//! Live task controls share the existing non-activating host, not its shader.
use super::*;
use rune::ScrollSpec;

pub(super) const STOP: (Color, Color, Color) =
    (CORAL_SOFT, CORAL, crate::palette::rgba8(248, 113, 113, 82));
pub(super) const GAP: f32 = 10.0;
const RADIUS: f32 = 16.0;
const LEFT: f32 = (PILL_SURFACE.0 - MAX_WIDTH) * 0.5;
const HEADER: f32 = 44.0;
const ROW: f32 = 62.0;
const BOTTOM: f32 = 8.0;

impl PillOverlayState {
    pub(crate) fn set_tasks(&mut self, tasks: Vec<TaskView>) {
        if tasks.is_empty() && !self.tasks.is_empty() && self.shown {
            // Keep disappearing rows for paint only; never let an obsolete
            // task or approval receive input after its ID has gone away.
            self.outgoing_tasks = std::mem::take(&mut self.tasks);
        }
        self.tasks = tasks;
        if self.expanded && self.tasks.is_empty() && self.problem().is_none() {
            self.expand(false);
        } else if self.expanded {
            self.place();
        }
    }

    pub(super) fn capsule_tasks(&self) -> &[TaskView] {
        if self.is_visible() {
            &self.tasks
        } else {
            &self.outgoing_tasks
        }
    }

    fn panel_tasks(&self) -> &[TaskView] {
        if self.tasks.is_empty() && !self.expanded {
            &self.outgoing_tasks
        } else {
            &self.tasks
        }
    }

    pub(super) fn drawer_mounted(&self) -> bool {
        self.expanded || self.motion.drawer.value.get() > 0.0
    }

    pub(crate) fn expand(&mut self, open: bool) {
        self.expanded = open && (!self.tasks.is_empty() || self.problem().is_some());
        self.reset_deadline();
        if !self.shown {
            self.motion.drawer.settle(self.expanded);
        }
        if self.expanded && self.handle.is_some() {
            self.work_area =
                WorkArea::for_overlay(self.handle.as_ref(), self.work_area.map(|a| a.origin));
        }
        #[cfg(windows)]
        {
            self.dismiss_watch = self
                .handle
                .as_ref()
                .filter(|_| self.expanded)
                .map(watch_dismissal);
        }
        self.place();
    }

    fn panel_top(&self) -> f32 {
        (PILL_SURFACE.1 + self.target_size().1) * 0.5 + GAP
    }

    pub(super) fn panel_height(&self) -> f32 {
        let available = self.work_area.map_or(380.0, |area| {
            let content = area.height - 2.0 * area.inset - self.target_size().1 - GAP;
            let available = if area.contain_host {
                content.min(area.height - self.panel_top() - RADIUS)
            } else {
                content
            };
            available.clamp(0.0, 380.0)
        });
        let tasks = self.panel_tasks();
        let approvals = tasks.iter().filter(|t| t.approval.is_some()).count();
        let details = if self.problem().is_some() { 104.0 } else { 0.0 };
        (HEADER + BOTTOM + details + ROW * tasks.len() as f32 + 86.0 * approvals as f32)
            .min(available)
    }

    pub(crate) fn surface_size(&self) -> (f32, f32) {
        if self.drawer_mounted() {
            (
                PILL_SURFACE.0,
                self.panel_top() + self.panel_height() + RADIUS,
            )
        } else {
            PILL_SURFACE
        }
    }

    #[cfg(any(windows, test))]
    fn contains_pointer(&self, (x, y): (f32, f32)) -> bool {
        let inside = |[left, top, width, height]: [f32; 4], radius: f32| {
            STRIPS.iter().any(|&(dx, dy)| {
                x >= left + dx * radius
                    && x < left + width - dx * radius
                    && y >= top + dy * radius
                    && y < top + height - dy * radius
            })
        };
        let pill = self.drawn.get();
        inside(pill, corner_radius(pill[3]))
            || (self.expanded
                && inside(
                    [
                        LEFT,
                        self.panel_top() + self.motion.panel_offset.get()[1],
                        MAX_WIDTH,
                        self.panel_height() * self.motion.drawer.value.get(),
                    ],
                    RADIUS,
                ))
    }
}

#[cfg(windows)]
const ESCAPE: u8 = 1;

// A nonactivating overlay cannot receive Escape or presses that pass through
// to another app. Sample just those buttons off the render loop, without a
// global hook or capture. Dropping the drawer's token also invalidates any
// queued press from this opening, even if it was immediately reopened.
#[cfg(windows)]
fn watch_dismissal(handle: &OverlayHandle<PillOverlayState>) -> Arc<()> {
    let token = Arc::new(());
    let watch = Arc::downgrade(&token);
    let handle = handle.clone();
    let mut previous = dismiss_keys();
    std::thread::Builder::new()
        .name("haste-drawer".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(16));
            if watch.strong_count() == 0 {
                break;
            }
            let keys = dismiss_keys();
            let pressed = keys & !previous;
            previous = keys;
            if pressed == 0 {
                continue;
            }
            let click = if pressed & ESCAPE != 0 {
                None
            } else {
                let Some(point) = pointer_position().and_then(|p| handle.screen_to_local(p)) else {
                    continue;
                };
                Some(point)
            };
            let opening = watch.clone();
            handle.update_if(move |s, _| {
                if opening.strong_count() == 0
                    || s.dragging.is_some()
                    || click.is_some_and(|point| s.contains_pointer(point))
                {
                    return false;
                }
                s.expand(false);
                true
            });
        })
        .expect("spawn drawer dismissal watcher");
    token
}

#[cfg(windows)]
fn dismiss_keys() -> u8 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    // SAFETY: these virtual-key queries have no pointer arguments or side effects
    // on focus. Only the current down bit is used, never the shared latch bit.
    let down = |key: u16| unsafe { (GetAsyncKeyState(i32::from(key)) < 0) as u8 };
    down(VK_ESCAPE) | (down(VK_LBUTTON) << 1) | (down(VK_RBUTTON) << 2) | (down(VK_MBUTTON) << 3)
}

pub(super) fn toggle(s: &PillOverlayState) -> El {
    let tasks = s.capsule_tasks();
    let count = tasks.len();
    let noun = if count == 1 { "task" } else { "tasks" };
    let arrow = if s.expanded { "▴" } else { "▾" };
    let mut colors = if tasks.iter().any(|task| task.approval.is_some()) {
        (GOLD_SOFT, GOLD, GOLD_BORDER)
    } else {
        ACCENT
    };
    if s.uses_chrome() {
        colors.0 = OBSIDIAN_CARD;
    }
    action(
        "pill-tasks",
        &format!("{count} {noun}  {arrow}"),
        colors,
        |s, _| s.expand(!s.expanded),
    )
    .label(if s.expanded {
        "Hide tasks"
    } else {
        "Show tasks"
    })
}

pub(super) fn panel(s: &PillOverlayState, reduced: bool) -> El {
    let mut list = col()
        .key("task-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let problem = s.problem();
    if let Some(message) = problem {
        list = list.child(
            col()
                .w_full()
                .px(16.0)
                .pb(12.0)
                .child(text(message).font(type_::BODY).color(PEARL_TEXT).wrap()),
        );
    }
    for task in s.panel_tasks() {
        list = list.child(task_row(task));
    }
    let header = row()
        .w_full()
        .h(HEADER)
        .pl(16.0)
        .pr(12.0)
        .center_y()
        .gap(12.0);
    let header = if problem.is_some() {
        header
            .child(text("What happened").font(type_::BODY).color(PEARL_TEXT))
            .child(spacer())
            .child(action("copy-details", "Copy details", ACCENT, |s, _| {
                if let Some(message) = s.problem() {
                    let _ = clipboard::copy_text(message);
                }
            }))
    } else {
        header
            .child(text("Tasks").font(type_::BODY).color(PEARL_TEXT))
            .child(
                text("Select a task to follow its progress")
                    .font(CAPTION)
                    .color(SLATE_MUTED),
            )
            .child(spacer())
    };
    let header = header.child(action("tasks-hide", "Hide", NEUTRAL, |s, _| {
        s.expand(false)
    }));
    let mut panel = col()
        .key("task-panel")
        .transition_motion(Anim::INSTANT, Anim::INSTANT)
        .pin(Some(LEFT), Some(s.panel_top()), Some(LEFT), None)
        .h(s.panel_height())
        .pb(BOTTOM)
        .fill(OBSIDIAN_CARD)
        .radius(RADIUS)
        .clip_rounded(RADIUS)
        .border(1.0, OBSIDIAN_BORDER)
        .child(header)
        .child(list);
    if !reduced {
        // The scroll viewport stays laid out. Reveal its clip from the top
        // instead of shrinking the text and reflowing rows on every frame.
        panel = panel
            .origin(0.5, 0.0)
            .live_h_frac(&s.motion.drawer.value)
            .live_opacity(&s.motion.drawer.value)
            .live_offset(&s.motion.panel_offset);
    }
    let panel = rounded_hit(panel, RADIUS);
    if s.expanded {
        panel
    } else {
        panel.inert()
    }
}

fn task_row(task: &TaskView) -> El {
    // The runtime gives each approval a fresh view id. Key the entire subtree
    // by it so a press can never finish on a replacement approval or row.
    let id = task.id;
    let paused = task.paused;
    let color = if task.approval.is_some() {
        GOLD
    } else if paused {
        SLATE_MUTED
    } else {
        VIOLET
    };
    let mut detail = row().center_y().gap(6.0).child(dot(color));
    if task.selected {
        detail = detail.child(text("Selected").font(CAPTION).color(VIOLET));
    }
    if paused {
        detail = detail.child(text("Paused").font(CAPTION).color(PEARL_TEXT));
    }
    if !paused || task.activity != "Paused" {
        detail = detail.child(
            text(task.activity.as_str())
                .font(CAPTION)
                .color(SLATE_MUTED)
                .truncate(),
        );
    }
    let summary = col()
        .key(format!("select-{id}").as_str())
        .min_w(0.0)
        .grow(1.0)
        .gap(4.0)
        .padding(6.0)
        .radius(8.0)
        .hover(PEARL_TEXT.alpha(0.07))
        .press(PEARL_TEXT.alpha(0.12))
        .cursor(Cursor::Pointer)
        .label(task.title.as_str())
        .on_press(move |s: &mut PillOverlayState, _: &mut Tx| {
            (s.callbacks.on_command)(SessionCommand::Select(id))
        })
        .child(
            text(task.title.as_str())
                .font(type_::BODY)
                .color(PEARL_TEXT)
                .truncate(),
        )
        .child(detail);
    let main = row()
        .w_full()
        .h(ROW - 1.0)
        .center_y()
        .pl(10.0)
        .pr(12.0)
        .gap(6.0)
        .child(summary)
        .child(action(
            &format!("pause-{id}"),
            if paused { "Resume" } else { "Pause" },
            if paused { ACCENT } else { NEUTRAL },
            move |s, _| {
                (s.callbacks.on_command)(SessionCommand::Pause(id, !paused));
            },
        ))
        .child(action(
            &format!("steer-{id}"),
            "Steer",
            NEUTRAL,
            move |s, _| {
                (s.callbacks.on_command)(SessionCommand::SteerTask(id));
            },
        ))
        .child(action(&format!("stop-{id}"), "Stop", STOP, move |s, _| {
            (s.callbacks.on_command)(SessionCommand::StopTask(id));
        }));
    let mut item = col()
        .key(id.to_string().as_str())
        .w_full()
        .child(el().h(1.0).w_full().fill(OBSIDIAN_BORDER))
        .child(main);
    if task.selected {
        item = item.fill(VIOLET_SOFT);
    }
    if let Some(prompt) = &task.approval {
        // Never ellipsize a decision. The buttons follow the complete wrapped
        // prompt inside the scrollable region, even for a very long request.
        item = item.child(
            col()
                .w_full()
                .px(16.0)
                .pb(12.0)
                .gap(8.0)
                .child(text(prompt.as_str()).font(type_::BODY).color(GOLD).wrap())
                .child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(action(
                            &format!("deny-{id}"),
                            "Deny",
                            NEUTRAL,
                            move |s, _| {
                                (s.callbacks.on_command)(SessionCommand::Decide(id, false));
                            },
                        ))
                        .child(action(
                            &format!("approve-{id}"),
                            "Approve",
                            (GOLD_SOFT, GOLD, GOLD_BORDER),
                            move |s, _| {
                                (s.callbacks.on_command)(SessionCommand::Decide(id, true));
                            },
                        )),
                ),
        );
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u64, paused: bool) -> TaskView {
        TaskView {
            id,
            title: format!("Review build {id}"),
            activity: "Collecting logs".into(),
            approval: None,
            paused,
            selected: !paused,
        }
    }

    fn runtime(mut state: PillOverlayState) -> rune::Runtime<PillOverlayState> {
        state.settle_geometry();
        let size = state.surface_size();
        let mut rt = rune::Runtime::with_text(
            state,
            pill_view,
            size,
            rune::Env::default(),
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.settle_all();
        rt.frame(0.0);
        rt
    }

    #[test]
    fn long_partials_never_crowd_out_the_hare_or_lock_or_resize_chrome_only() {
        use ListeningStyle::{Both, Holofilm, Transcript};
        for (style, holographic, words) in [
            (Holofilm, true, false),
            (Holofilm, false, false),
            (Both, true, true),
            (Transcript, true, true),
        ] {
            let mut s = PillOverlayState::new(false, PillCallbacks::default());
            s.listening = style;
            s.holographic = holographic;
            s.set_pill_state(PillState::Listening {
                locked: true,
                partial: "Still speaking ".repeat(30),
            });
            let rt = runtime(s);
            let [_, _, width, height] = rt.state.uniforms(PILL_SURFACE, 1.0).size;
            if words {
                assert!(width > CHROME_SIZE.0 && width <= MAX_WIDTH);
            } else {
                assert_eq!((width, height), CHROME_SIZE);
            }
            assert_eq!(rt.find("live-words-clip").is_some(), words);
            let left = (PILL_SURFACE.0 - width) * 0.5;
            let (hare, _) = rt.find("hare").unwrap();
            let (lock, _) = rt.find("lock-dot").unwrap();
            assert!(left < hare && hare < lock && lock < left + width);
        }
    }

    #[test]
    fn a_quick_success_exits_but_a_task_survives_dictation_and_deadlines() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let start = Instant::now();
        let mut artifacts = haste_core::storage::DevArtifacts::default();
        artifacts.report.attempts.push(haste_core::events::Attempt {
            action: "launch_app".into(),
            completed: 1,
            requested: 1,
            ..Default::default()
        });
        s.set_pill_state(PillState::Done {
            summary: "Opened Spotify".into(),
            artifacts,
        });
        s.sync_visibility();
        s.settle_geometry();
        s.set_pill_state(PillState::Idle);
        assert!(!s.expire(start + Duration::from_millis(300)));
        assert!(s.expire(Instant::now() + Duration::from_secs(1)));
        assert!(!s.is_visible());
        assert!(matches!(s.display_state(), PillState::Done { .. }));
        s.set_tasks(vec![task(4, false)]);
        s.sync_visibility();
        s.set_pill_state(PillState::Listening {
            locked: false,
            partial: "hello".into(),
        });
        s.set_pill_state(PillState::Idle);
        assert!(!s.expire(start + Duration::from_secs(60)));
        assert!(s.is_visible() && s.holo_mode() == HoloMode::Working);
        assert_eq!(s.capsule_tasks()[0].id, 4);
    }

    #[test]
    fn expanded_error_keeps_its_fix_readable_until_closed_or_interrupted() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Error {
            message: "Microphone unavailable\nSelect a different input.".into(),
        });
        s.sync_visibility();
        let mut rt = runtime(s);
        rt.poll = Some(PillOverlayState::poll);
        rt.frame(0.0);
        assert!(rt.next_wake().is_some());
        rt.click("pill-details");
        assert!(rt.state.expanded);
        rt.frame(0.25);
        assert_eq!(rt.next_wake(), None);
        rt.state.set_pill_state(PillState::Idle);
        assert!(!rt.state.expire(Instant::now() + Duration::from_secs(60)));
        assert!(rt.state.problem().unwrap().contains("different input"));
        assert!(rt.state.surface_size().1 > PILL_SURFACE.1);
        rt.state.expand(false);
        assert!(rt.state.auto_hide_at.is_some());
        rt.state.expand(true);
        rt.state.set_pill_state(PillState::Listening {
            locked: false,
            partial: String::new(),
        });
        assert!(!rt.state.expanded && rt.state.problem().is_none());
        assert!(rt.state.auto_hide_at.is_none());
    }

    #[test]
    fn dictation_keeps_the_count_and_controls_routed_to_the_chosen_task() {
        let (tx, commands) = std::sync::mpsc::channel();
        let mut state = PillOverlayState::new(
            false,
            PillCallbacks {
                on_command: Arc::new(move |command| tx.send(command).unwrap()),
                ..Default::default()
            },
        );
        state.set_pill_state(PillState::Listening {
            locked: true,
            partial: "Still speaking ".repeat(30),
        });
        let mut pending = task(13, false);
        pending.selected = false;
        pending.approval = Some("Submit the build?".into());
        state.set_tasks(vec![task(7, false), task(9, true), pending]);
        state.expand(true);
        let mut rt = runtime(state);
        let (x, y) = rt.find("pill-tasks").unwrap();
        assert!(x < PILL_SURFACE.0 && rt.state.contains_pointer((x, y)));
        assert!(rt.find("select-9").unwrap().1 > y);
        rt.click("select-9");
        rt.click("pause-9");
        rt.click("pause-7");
        rt.click("steer-9");
        rt.click("stop-7");
        rt.click("approve-13");
        rt.click("tasks-hide");
        assert!(matches!(commands.try_recv(), Ok(SessionCommand::Select(9))));
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Pause(9, false))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Pause(7, true))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::SteerTask(9))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StopTask(7))
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Decide(13, true))
        ));
        assert!(commands.try_recv().is_err());
        assert!(!rt.state.expanded);
        assert!(matches!(
            rt.state.state,
            PillState::Listening { locked: true, .. }
        ));
        rt.click("pill-tasks");
        assert!(rt.state.expanded);
        rt.state.set_tasks(Vec::new());
        assert!(!rt.state.expanded && rt.state.is_visible());
    }

    #[test]
    fn drawer_reverses_without_relocating_the_pill_or_reviving_a_removed_task() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.work_area = Some(WorkArea {
            left: 0.0,
            top: 0.0,
            width: 1280.0,
            height: 720.0,
            inset: 6.0,
            contain_host: false,
            origin: (0, 0),
            scale: 1.0,
        });
        s.set_tasks(vec![task(1, false), task(2, true)]);
        s.settle_geometry();
        s.sync_visibility();
        let rest = s.clamped(s.drag_offset);
        s.expand(true);
        let full_size = s.surface_size();
        assert!(s.step_motion(0.0));
        let stack = s.clamped(s.drag_offset);
        assert_eq!(stack.1 + s.motion.stack_offset.get()[1], rest.1);
        assert!(s.step_motion(0.08));
        let mid = s.motion.stack_offset.get()[1];
        assert!(mid > 0.0 && mid < rest.1 - stack.1);
        s.expand(false);
        assert!(s.step_motion(0.09));
        assert_eq!(s.motion.stack_offset.get()[1], mid);
        assert_eq!(s.surface_size(), full_size);
        assert!(s.step_motion(0.12));
        let closing = s.motion.stack_offset.get()[1];
        assert!(closing > mid);
        s.expand(true);
        assert!(s.step_motion(0.13));
        assert_eq!(s.motion.stack_offset.get()[1], closing);
        s.set_tasks(Vec::new());
        assert!(!s.expanded && s.capsule_tasks().is_empty());
        assert!(s.step_motion(0.14));
        assert_eq!(s.surface_size(), full_size);
        assert!(!s.step_motion(0.35));
        assert_eq!(s.surface_size(), PILL_SURFACE);
        assert_eq!(stack.1 + s.motion.stack_offset.get()[1], rest.1);
        assert_eq!(s.motion.offset.get(), [0.0; 2]);
        assert_eq!(s.clamped(s.drag_offset), rest);
        assert!(s.panel_tasks().is_empty());
    }

    #[test]
    fn a_short_work_area_scrolls_below_the_pill_without_moving_its_resting_point() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let area = WorkArea {
            left: 0.0,
            top: 0.0,
            width: 800.0,
            height: 360.0,
            inset: 16.0,
            contain_host: true,
            origin: (-1200, 0),
            scale: 1.5,
        };
        s.work_area = Some(area);
        s.drag_offset = (260.0, 0.0);
        s.set_tasks((1..=8).map(|id| task(id, true)).collect());
        s.settle_geometry();
        let resting = s.clamped(s.drag_offset);
        s.expand(true);
        let (x, y) = s.clamped(s.drag_offset);
        let top = area.height - PILL_SURFACE.1 + y;
        assert!(top >= 0.0 && top + s.surface_size().1 <= area.height);
        assert!(area.width * 0.5 + x + PILL_SURFACE.0 * 0.5 <= area.width);
        assert!(area.width * 0.5 + x + MAX_WIDTH * 0.5 <= area.width - area.inset);
        assert!(top + s.panel_top() + s.panel_height() <= area.height - area.inset);
        assert!(top + s.drawn.get()[1] >= area.inset);
        let center = PILL_SURFACE.0 * 0.5;
        assert!(s.contains_pointer((center, s.panel_top() + HEADER)));
        assert!(!s.contains_pointer((center, s.panel_top() - GAP * 0.5)));
        assert!(!s.contains_pointer((LEFT, s.panel_top())));
        s.set_tasks(Vec::new());
        assert!(!s.is_visible());
        assert_eq!(s.clamped(s.drag_offset), resting);
    }
}
