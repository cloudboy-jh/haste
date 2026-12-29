//! The drawer and capsule share a non-activating host and one liquid silhouette.
use super::*;
use rune::ScrollSpec;

pub(super) const NECK: f32 = 14.0;
pub(super) const RADIUS: f32 = 26.0;
fn menu_width() -> f32 {
    if *crate::DEV {
        222.0
    } else {
        172.0
    }
}
const MENU_PAD: f32 = 8.0;
const MENU_ROW: f32 = 40.0;
const INSET: f32 = 22.0;
const HEADER: f32 = 56.0;
const ROW: f32 = 62.0;
const BOTTOM: f32 = 14.0;
const DECISION_HEIGHT: f32 = 28.0;
const DECISION_GAP: f32 = 8.0;

impl PillOverlayState {
    pub(crate) fn set_tasks(&mut self, tasks: Vec<TaskView>) {
        if tasks.is_empty() && !self.tasks.is_empty() && self.shown {
            // Keep disappearing rows for paint only; never let an obsolete
            // task or approval receive input after its ID has gone away.
            self.outgoing_tasks = std::mem::take(&mut self.tasks);
        }
        self.tasks = tasks;
        if self.expanded {
            match self.panel {
                #[cfg(target_os = "macos")]
                Panel::Dispatch if self.tasks.len() != 1 => {
                    self.set_panel(Panel::Tasks, !self.tasks.is_empty());
                }
                Panel::Tasks if self.tasks.is_empty() && self.problem().is_none() => {
                    self.expand(false)
                }
                Panel::Menu if !self.idle_capsule() => self.expand(false),
                _ => self.place(),
            }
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
        #[cfg(target_os = "macos")]
        if open && self.has_dispatch() {
            self.set_panel(Panel::Dispatch, true);
            return;
        }
        let panel = if self.has_reading() {
            Panel::Reading
        } else if self.idle_capsule() {
            Panel::Menu
        } else {
            Panel::Tasks
        };
        self.set_panel(panel, open);
    }

    pub(super) fn set_panel(&mut self, panel: Panel, open: bool) {
        #[cfg(target_os = "macos")]
        if self.companion.is_some() {
            // No floating drawer, display lookup or global dismissal watcher.
            return;
        }
        if open {
            #[cfg(target_os = "macos")]
            if panel == Panel::Dispatch {
                self.reading_height = match self.state {
                    PillState::Thinking | PillState::ToolRunning { .. } => 130.0,
                    // The host can shrink after wrapping, but must fit the
                    // whole scroll viewport on a long prompt's first frame.
                    _ => conversation::MAX_HEIGHT,
                };
            }
            self.panel = panel;
        }
        self.expanded = open
            && match panel {
                #[cfg(target_os = "macos")]
                Panel::Dispatch => self.has_dispatch(),
                Panel::Tasks => !self.tasks.is_empty() || self.problem().is_some(),
                Panel::Reading => self.has_reading(),
                Panel::Menu => self.idle_capsule(),
            };
        // Opening task controls must not restart a conversational reply.
        if !matches!(self.state, PillState::Reply { .. }) {
            self.reset_deadline();
        }
        if !self.shown && self.handle.is_none() {
            self.motion.drawer.settle(self.expanded);
        }
        if self.expanded && self.handle.is_some() {
            self.work_area =
                WorkArea::for_overlay(self.handle.as_ref(), self.work_area.map(|a| a.origin));
            #[cfg(target_os = "macos")]
            {
                self.work_area = self.work_area.map(|area| area.for_drop(self.drag_offset.1));
            }
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            self.dismiss_watch = self
                .handle
                .as_ref()
                .filter(|_| self.expanded)
                .map(|handle| watch_dismissal(handle, None, Self::dismiss_from));
        }
        self.place();
    }

    // Choose the roomier side of the resting capsule, not of the resized
    // native window. Keep this choice steady throughout a drag.
    pub(super) fn above(&self) -> bool {
        let offset = self.dragging.as_ref().map_or(self.drag_offset, |d| d.start);
        self.work_area
            .is_none_or(|area| offset.1 >= (PILL_SURFACE.1 - area.height) * 0.5)
    }

    pub(super) fn direction(&self) -> f32 {
        if self.above() {
            -1.0
        } else {
            1.0
        }
    }

    fn anchor_span(&self) -> f32 {
        (PILL_SURFACE.1 + self.target_size().1) * 0.5 + NECK
    }

    fn panel_top(&self) -> f32 {
        if self.above() {
            RADIUS
        } else {
            self.anchor_span()
        }
    }

    pub(super) fn rise(&self, height: f32) -> f32 {
        if self.above() {
            (height - PILL_SURFACE.1).max(0.0)
        } else {
            0.0
        }
    }

    pub(super) fn panel_width(&self) -> f32 {
        if self.panel == Panel::Menu {
            menu_width()
        } else {
            MAX_WIDTH
        }
    }

    pub(super) fn panel_height(&self) -> f32 {
        let available = self.work_area.map_or(380.0, |area| {
            let content = area.height - 2.0 * area.inset - self.target_size().1 - NECK;
            let available = if area.contain_host {
                content.min(area.height - self.anchor_span() - RADIUS)
            } else {
                content
            };
            available.clamp(0.0, 380.0)
        });
        if self.panel == Panel::Menu {
            let rows = if cfg!(target_os = "macos") { 4.0 } else { 2.0 };
            return (2.0 * MENU_PAD + rows * MENU_ROW).min(available);
        }
        #[cfg(target_os = "macos")]
        if self.panel == Panel::Dispatch {
            return self.reading_height.min(available);
        }
        if self.panel == Panel::Reading {
            return self.reading_height.min(available);
        }
        let tasks = self.panel_tasks();
        let mut height = HEADER + BOTTOM + ROW * tasks.len() as f32;
        if let Some(message) = self.problem() {
            height += detail_height(problem_copy(message).1, available);
            if !tasks.is_empty() {
                height += HEADER;
            }
        }
        for task in tasks {
            if height >= available {
                return available;
            }
            if let Some(prompt) = &task.approval {
                height += detail_height(prompt, available) + DECISION_HEIGHT + 2.0 * DECISION_GAP;
                #[cfg(not(target_os = "macos"))]
                if !task.choices.is_empty() {
                    height += task
                        .choices
                        .iter()
                        .map(|label| detail_height(label, available) + 18.0)
                        .sum::<f32>()
                        - DECISION_HEIGHT;
                }
            }
        }
        height.min(available)
    }

    pub(crate) fn surface_size(&self) -> (f32, f32) {
        if self.drawer_mounted() {
            (
                PILL_SURFACE.0,
                self.anchor_span() + self.panel_height() + RADIUS,
            )
        } else {
            PILL_SURFACE
        }
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn dismiss_from(&mut self, click: Option<(f32, f32)>) -> bool {
        if self.dragging.is_some() || click.is_some_and(|point| self.contains_pointer(point)) {
            return false;
        }
        self.expand(false);
        true
    }

    #[cfg(any(windows, target_os = "macos", test))]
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
        let on_pill = inside(pill, corner_radius(pill[3]));
        if on_pill || !self.expanded {
            return on_pill;
        }
        let [cx, cy, w, h] = self.liquid_panel(pill);
        let neck = neck_width(pill[2]);
        let anchor = pill[0] + pill[2] * 0.5;
        let edge = pill[1] + pill[3] * 0.5;
        inside([cx - w * 0.5, cy - h * 0.5, w, h], RADIUS)
            || ((x - anchor).abs() <= neck * 0.5 && (edge.min(cy)..=edge.max(cy)).contains(&y))
    }
}

#[cfg(any(windows, target_os = "macos"))]
const ESCAPE: u8 = 1;

// A nonactivating overlay cannot receive Escape or presses that pass through
// to another app. Sample just those buttons off the render loop, without a
// global hook or capture. Dropping the drawer's token also invalidates any
// queued press from this opening, even if it was immediately reopened.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn watch_dismissal<T: 'static>(
    handle: &OverlayHandle<T>,
    toggle: Option<[i32; 4]>,
    dismiss: fn(&mut T, Option<(f32, f32)>) -> bool,
) -> Arc<()> {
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
                let Some(point) = pointer_position().and_then(|p| {
                    // A tray click toggles on release. Don't close on its down edge.
                    if toggle.is_some_and(|[x, y, w, h]| {
                        (x..x + w).contains(&p.0) && (y..y + h).contains(&p.1)
                    }) {
                        return None;
                    }
                    handle.screen_to_local(p)
                }) else {
                    continue;
                };
                Some(point)
            };
            let opening = watch.clone();
            handle.update_if(move |s, _| opening.strong_count() != 0 && dismiss(s, click));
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

#[cfg(target_os = "macos")]
fn dismiss_keys() -> u8 {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceKeyState(source: i32, key: u16) -> bool;
        fn CGEventSourceButtonState(source: i32, button: u32) -> bool;
    }
    const COMBINED_SESSION: i32 = 0;
    const ESCAPE_KEY: u16 = 53;
    // SAFETY: these read-only queries take scalar key and mouse button codes.
    unsafe {
        u8::from(CGEventSourceKeyState(COMBINED_SESSION, ESCAPE_KEY))
            | (u8::from(CGEventSourceButtonState(COMBINED_SESSION, 0)) << 1)
            | (u8::from(CGEventSourceButtonState(COMBINED_SESSION, 1)) << 2)
            | (u8::from(CGEventSourceButtonState(COMBINED_SESSION, 2)) << 3)
    }
}

pub(super) fn toggle(s: &PillOverlayState) -> El {
    let c = s.colors();
    let tasks = s.capsule_tasks();
    let open = s.expanded && s.panel == Panel::Tasks;
    let tint = if tasks.iter().any(|task| task.approval.is_some()) {
        c.gold
    } else if open {
        c.violet
    } else {
        c.text
    };
    text_control(
        c,
        "pill-tasks",
        if open { "Hide tasks" } else { "Show tasks" },
        move |s, _| s.set_panel(Panel::Tasks, !open),
    )
    .px(6.0)
    .gap(4.0)
    .child(glyph(Glyph::Tasks, tint))
    .child(
        text(tasks.len().to_string().as_str())
            .font(LABEL)
            .color(tint),
    )
}

fn text_control(
    c: &PillColors,
    key: &str,
    label: &str,
    handler: impl Fn(&mut PillOverlayState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .label(label)
        .role("button")
        .h(DECISION_HEIGHT)
        .px(10.0)
        .center()
        .radius(DECISION_HEIGHT * 0.5)
        .hover(c.text.alpha(0.07))
        .press(c.text.alpha(0.12))
        .cursor(Cursor::Pointer)
        .on_press(handler)
}

fn detail_height(message: &str, available: f32) -> f32 {
    // Only budget the viewport here. Rune wraps the complete text below, including
    // URLs and identifiers. Avoid scanning large reports on every animation frame.
    const COLUMNS: usize = 48;
    if (message.len() / COLUMNS) as f32 * BODY.line_height >= available {
        return available;
    }
    let lines: usize = message
        .lines()
        .map(|line| line.len().max(1).div_ceil(COLUMNS))
        .sum();
    lines as f32 * BODY.line_height
}

fn detail_text(message: &str, c: &PillColors) -> El {
    text(message)
        .w_full()
        .font(BODY)
        .color(c.text)
        .wrap_anywhere()
}

fn heading(c: &PillColors, title: &str) -> El {
    row()
        .w_full()
        .h(HEADER)
        .pl(INSET)
        .pr(INSET - 6.0)
        .pt(6.0)
        .center_y()
        .gap(4.0)
        .child(text(title).font(HEADING).color(c.title).truncate())
        .child(spacer())
}

// Promote a short diagnosis, but never truncate the only copy of a failure.
fn problem_copy(message: &str) -> (&str, &str) {
    match message.split_once('\n') {
        Some((title, fix)) if !title.is_empty() && title.len() <= 26 && !fix.trim().is_empty() => {
            (title.trim_end_matches('.'), fix)
        }
        _ => ("Couldn’t finish", message),
    }
}

fn task_contents(s: &PillOverlayState, panel: El) -> El {
    let c = s.colors();
    let mut list = col()
        .key("task-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(10.0);
    let tasks = s.panel_tasks();
    let header = if let Some(message) = s.problem() {
        let (title, detail) = problem_copy(message);
        list = list.child(col().w_full().px(INSET).child(detail_text(detail, c)));
        if !tasks.is_empty() {
            list = list.child(heading(c, "Tasks"));
        }
        heading(c, title).child(icon_button(
            "copy-details",
            "Copy details",
            Glyph::Copy,
            c.text,
            |s, _| {
                if let Some(message) = s.problem() {
                    let _ = clipboard::copy_text(message);
                }
            },
        ))
    } else {
        heading(
            c,
            if tasks.iter().any(|t| !t.choices.is_empty()) {
                "Needs an answer"
            } else if tasks.iter().any(|t| t.approval.is_some()) {
                "Waiting for your approval"
            } else if tasks.iter().all(|t| t.paused) {
                "Work paused"
            } else {
                "In progress"
            },
        )
    };
    for task in tasks {
        list = list.child(task_row(task, c));
    }
    #[cfg(target_os = "macos")]
    let header = header.child(icon_button(
        "tasks-activity",
        "Open Activity",
        Glyph::Tasks,
        c.text,
        open_activity,
    ));
    let header = header.child(icon_button(
        "tasks-hide",
        "Hide",
        Glyph::Collapse,
        c.muted,
        |s, _| s.expand(false),
    ));
    panel.key("task-panel").pb(BOTTOM).child(header).child(list)
}

fn menu_row(
    c: &PillColors,
    key: &str,
    label: &str,
    icon: Glyph,
    handler: impl Fn(&mut PillOverlayState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .label(label)
        .w_full()
        .h(MENU_ROW)
        .center_y()
        .px(14.0)
        .gap(12.0)
        .radius(RADIUS - MENU_PAD)
        .hover(c.text.alpha(0.09))
        .press(c.text.alpha(0.15))
        .cursor(Cursor::Pointer)
        .on_press(handler)
        .child(glyph(icon, c.text))
        .child(text(label).font(LABEL).color(c.title))
}

#[cfg(target_os = "macos")]
fn open_activity(s: &mut PillOverlayState, _: &mut Tx) {
    s.expand(false);
    (s.callbacks.on_open_activity)(None);
}

fn menu_contents(panel: El, c: &PillColors) -> El {
    let settings = if *crate::DEV {
        "Haste Dev Settings"
    } else {
        "Settings"
    };
    let panel = panel.key("pill-menu").padding(MENU_PAD);
    #[cfg(target_os = "macos")]
    let panel = panel
        .child(menu_row(
            c,
            "menu-command",
            "Start a task",
            Glyph::Steer,
            |s, _| {
                if s.idle_capsule() && s.permission.is_none() {
                    s.expand(false);
                    (s.callbacks.on_command)(SessionCommand::RecordTask(
                        haste_core::trace::Source::Pill,
                    ));
                }
            },
        ))
        .child(menu_row(
            c,
            "menu-activity",
            "Activity",
            Glyph::Tasks,
            open_activity,
        ));
    panel
        .child(menu_row(
            c,
            "menu-settings",
            settings,
            Glyph::Settings,
            |s, _| {
                s.expand(false);
                (s.callbacks.on_open_settings)();
            },
        ))
        .child(menu_row(
            c,
            "menu-auto-hide",
            "Auto-hide",
            Glyph::EyeOff,
            |s, _| {
                s.expand(false);
                s.set_pinned(false);
                (s.callbacks.on_pin_changed)(false);
            },
        ))
}

pub(super) fn panel(s: &PillOverlayState, reduced: bool) -> El {
    let left = (PILL_SURFACE.0 - s.panel_width()) * 0.5;
    let shell = col()
        .transition_motion(Anim::INSTANT, Anim::INSTANT)
        .pin(Some(left), Some(s.panel_top()), Some(left), None)
        .h(s.panel_height())
        .clip_rounded(RADIUS);
    // Keep hit regions behind content so the wheel reaches the viewport.
    let shell = rounded_hit(shell, RADIUS);
    let mut panel = match s.panel {
        #[cfg(target_os = "macos")]
        Panel::Dispatch => dispatch::contents(s, shell),
        Panel::Tasks => task_contents(s, shell),
        Panel::Reading => conversation::contents(s, shell),
        Panel::Menu => menu_contents(shell, s.colors()),
    };
    if !reduced {
        // The scroll viewport stays laid out. Reveal from the attached edge
        // instead of shrinking the text and reflowing rows on every frame.
        panel = panel
            .origin(0.5, if s.above() { 1.0 } else { 0.0 })
            .live_h_frac(&s.motion.extent)
            .live_opacity(&s.motion.content)
            .live_offset(&s.motion.panel_offset);
    }
    if s.expanded && (reduced || s.motion.content.get() > 0.0) {
        panel
    } else {
        panel.inert()
    }
}

fn task_row(task: &TaskView, c: &PillColors) -> El {
    // The runtime gives each approval a fresh view id. Key the entire subtree
    // by it so a press can never finish on a replacement approval or row.
    let id = task.id;
    let paused = task.paused;
    let pending = task.approval.is_some();
    let color = if pending {
        c.gold
    } else if task.selected && !paused {
        c.violet
    } else {
        c.muted
    };
    let mut detail = row().w_full().center_y().gap(6.0).child(
        el().key("status-dot")
            .size(5.0, 5.0)
            .radius(2.5)
            .fill(color),
    );
    if task.selected && !pending {
        detail = detail.child(text("Selected").font(SECONDARY).color(c.violet));
    }
    if paused {
        detail = detail.child(text("Paused").font(SECONDARY).color(c.text));
    }
    if !paused || task.activity != "Paused" {
        detail = detail.child(
            text(task.activity.as_str())
                .font(SECONDARY)
                .color(if pending { c.gold } else { c.muted })
                .truncate(),
        );
    }
    let summary = col()
        .key(format!("select-{id}").as_str())
        .min_w(0.0)
        .grow(1.0)
        .gap(3.0)
        .padding(6.0)
        .radius(10.0)
        .hover(c.text.alpha(0.07))
        .press(c.text.alpha(0.12))
        .cursor(Cursor::Pointer)
        .label(task.title.as_str())
        .on_press(move |s: &mut PillOverlayState, _: &mut Tx| {
            (s.callbacks.on_command)(SessionCommand::Select(id))
        })
        .child(
            text(task.title.as_str())
                .w_full()
                .font(SUBHEAD)
                .color(c.text)
                .truncate(),
        )
        .child(detail);
    let main = row()
        .w_full()
        .h(ROW)
        .center_y()
        .px(INSET - 6.0)
        .gap(4.0)
        .child(summary)
        .child(icon_button(
            &format!("pause-{id}"),
            if paused { "Resume" } else { "Pause" },
            if paused { Glyph::Resume } else { Glyph::Pause },
            if paused { c.violet } else { c.muted },
            move |s, _| {
                (s.callbacks.on_command)(SessionCommand::Pause(id, !paused));
            },
        ))
        .child(icon_button(
            &format!("steer-{id}"),
            "Steer",
            Glyph::Steer,
            c.muted,
            move |s, _| {
                (s.callbacks.on_command)(SessionCommand::SteerTask(id));
            },
        ))
        .child(icon_button(
            &format!("stop-{id}"),
            "Stop",
            Glyph::Stop,
            c.muted,
            move |s, _| {
                (s.callbacks.on_command)(SessionCommand::StopTask(id));
            },
        ));
    let mut item = col().key(id.to_string().as_str()).w_full().child(main);
    #[cfg(target_os = "macos")]
    if task.stopping {
        return item.inert();
    }
    if let Some(prompt) = &task.approval {
        // Never ellipsize a decision. The buttons follow the complete wrapped
        // prompt inside the scrollable region, even for a very long request.
        if !task.choices.is_empty() {
            let question = col()
                .w_full()
                .px(INSET)
                .gap(DECISION_GAP)
                .pb(DECISION_GAP)
                .child(detail_text(prompt, c));
            #[cfg(target_os = "macos")]
            {
                let open =
                    text_control(c, &format!("view-{id}"), "View in Activity", move |s, _| {
                        if s.tasks
                            .iter()
                            .any(|t| t.id == id && !t.choices.is_empty() && !t.stopping)
                        {
                            s.expand(false);
                            (s.callbacks.on_open_activity)(haste_core::daemon::feed::task_id(id));
                        }
                    })
                    .gap(5.0)
                    .child(text("View in Activity").font(LABEL).color(c.violet))
                    .child(glyph(Glyph::Arrow, c.violet));
                return item.child(question.child(row().justify_end().child(open)));
            }
            #[cfg(not(target_os = "macos"))]
            {
                let mut buttons = col().gap(6.0);
                for (index, label) in task.choices.iter().enumerate() {
                    let value = label.clone();
                    buttons = buttons.child(
                        row()
                            .key(format!("choice-{id}-{index}"))
                            .role("button")
                            .label(label.as_str())
                            .cursor(Cursor::Pointer)
                            .py(6.0)
                            .px(10.0)
                            .radius(8.0)
                            .fill(c.violet.alpha(0.1))
                            .hover(c.violet.alpha(0.2))
                            .child(detail_text(label, c))
                            .on_press(move |s: &mut PillOverlayState| {
                                if s.tasks
                                    .iter()
                                    .any(|t| t.id == id && t.choices.get(index) == Some(&value))
                                {
                                    (s.callbacks.on_command)(SessionCommand::Choose(id, index));
                                }
                            }),
                    );
                }
                return item.child(question.child(buttons));
            }
        }
        let no = decision_label(prompt, false);
        let yes = decision_label(prompt, true);
        let deny = text_control(c, &format!("deny-{id}"), no, move |s, _| {
            (s.callbacks.on_command)(SessionCommand::Decide(id, false));
        })
        .gap(4.0)
        .child(decision_icon(false, c.text))
        .child(text(no).font(LABEL).color(c.text));
        let approve = text_control(c, &format!("approve-{id}"), yes, move |s, _| {
            (s.callbacks.on_command)(SessionCommand::Decide(id, true));
        })
        .gap(4.0)
        .child(glyph(Glyph::Check, c.gold))
        .child(text(yes).font(LABEL).color(c.gold));
        item = item.child(
            col()
                .w_full()
                .px(INSET)
                .gap(DECISION_GAP)
                .pb(DECISION_GAP)
                .child(detail_text(prompt, c))
                .child(
                    row()
                        .w_full()
                        .justify_end()
                        .gap(6.0)
                        .child(deny)
                        .child(approve),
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
            choices: vec![],
            paused,
            selected: !paused,
            #[cfg(any(windows, target_os = "macos"))]
            can_follow_up: false,
            #[cfg(any(windows, target_os = "macos"))]
            stopping: false,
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
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.settle_all();
        rt.frame(0.0);
        rt
    }

    #[test]
    fn permission_repair_requires_a_click_and_clears_on_grant() {
        for (permission, anchor) in [
            (Permission::Accessibility, "accessibility"),
            (Permission::Microphone, "microphone"),
        ] {
            let (send, requests) = std::sync::mpsc::channel();
            let callbacks = PillCallbacks {
                on_request_permission: Some(Arc::new(move |key| {
                    send.send(key.to_owned()).unwrap()
                })),
                ..Default::default()
            };
            let mut s = PillOverlayState::new(false, callbacks);
            s.set_permission(Some(permission));
            let mut rt = runtime(s);
            assert!(rt.state.shown && rt.state.is_visible());
            assert!(requests.try_recv().is_err());
            rt.click("pill-permission");
            assert_eq!(requests.try_recv().unwrap(), anchor);
            assert!(rt.state.is_visible());
            rt.state.set_permission(None);
            assert!(!rt.state.is_visible());
            assert!(requests.try_recv().is_err());
        }
    }

    #[test]
    fn command_button_works_without_shortcuts_or_a_pinned_pill() {
        let (send, commands) = std::sync::mpsc::channel();
        let mut state = PillOverlayState::new(
            false,
            PillCallbacks {
                on_command: Arc::new(move |cmd| send.send(cmd).unwrap()),
                ..Default::default()
            },
        );
        state.set_permission(Some(Permission::Accessibility));
        let mut rt = runtime(state);
        rt.click("pill-command");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StartListening {
                source: haste_core::trace::Source::Pill,
            })
        ));
        rt.state.set_pill_state(PillState::Listening {
            locked: true,
            command: true,
            partial: String::new(),
        });
        rt.frame(0.02);
        rt.click("pill-drag-box");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StopListening)
        ));
    }

    #[test]
    fn permission_repair_waits_for_approval_tasks_and_result_expiry() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let mut pending = task(7, false);
        pending.approval = Some("Send the report?".into());
        s.set_tasks(vec![pending]);
        s.set_pill_state(PillState::NeedsApproval {
            action: "Send the report?".into(),
        });
        s.set_permission(Some(Permission::Accessibility));
        assert!(s.expanded);
        assert_eq!(s.repair(), None);
        s.set_pill_state(PillState::Idle);
        assert_eq!(s.repair(), None);
        assert_eq!(s.capsule_tasks()[0].id, 7);
        s.set_tasks(Vec::new());
        s.set_pill_state(PillState::Cancelled);
        let deadline = s.auto_hide_at.unwrap();
        s.set_permission(Some(Permission::Microphone));
        assert!(matches!(s.display_state(), PillState::Cancelled));
        assert!(s.expire(deadline));
        assert_eq!(s.repair(), Some(Permission::Microphone));
        assert!(!s.expire(deadline + PROBLEM));
        s.set_pinned(true);
        s.set_permission(None);
        assert!(s.is_visible() && s.mercury_target() == Some(false));
    }

    #[test]
    fn permission_repair_is_inert_in_preview_and_during_new_speech() {
        let mut preview = PillOverlayState::new(
            false,
            PillCallbacks {
                preview: true,
                ..Default::default()
            },
        );
        preview.set_permission(Some(Permission::Accessibility));
        assert!(!preview.is_visible());

        let mut s = PillOverlayState::new(
            true,
            PillCallbacks {
                on_request_permission: Some(Arc::new(|_| panic!("stale press requested access"))),
                ..Default::default()
            },
        );
        s.set_permission(Some(Permission::Accessibility));
        let mut rt = runtime(s);
        let (x, y) = rt.find("pill-permission").unwrap();
        rt.pointer_down(x, y);
        rt.state.set_pill_state(PillState::Listening {
            locked: false,
            command: false,
            partial: String::new(),
        });
        rt.pointer_up(x, y);
        assert_eq!(rt.state.repair(), None);
        assert_eq!(rt.state.mercury_target(), Some(true));
    }

    #[test]
    fn thinking_sweeps_across_the_matrix_then_gives_way_to_task_text() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Listening {
            locked: false,
            command: false,
            partial: String::new(),
        });
        s.sync_visibility();
        let mut rt = runtime(s);
        let s = &mut rt.state;
        let matrix = s.uniforms(PILL_SURFACE, 1.0).matrix;
        assert_eq!(matrix[3], 1.0);
        assert!((matrix[2] * VOICE_BANDS as f32 - VOICE_WIDTH).abs() < 0.01);
        s.set_pill_state(PillState::Thinking);
        let peak = |s: &PillOverlayState| {
            s.bands
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0
        };
        s.advance(0.05, false);
        let first = peak(s);
        s.advance(0.2, false);
        assert!(peak(s) > first);
        s.set_pill_state(PillState::ToolRunning {
            tool: "browser".into(),
            activity: "Reading page".into(),
        });
        s.step_motion(0.2);
        s.step_motion(0.26);
        let reveal = s.uniforms(PILL_SURFACE, 1.0).matrix[3];
        assert!(reveal > 0.0 && reveal < 1.0);
        s.step_motion(0.4);
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).matrix[3], 0.0);
        assert_eq!(s.holo_mode(), HoloMode::Working);
    }

    #[test]
    fn first_words_expand_the_same_pill_and_command_removes_them() {
        for pinned in [false, true] {
            let mut s = PillOverlayState::new(pinned, PillCallbacks::default());
            let listen = |command, words: &str| PillState::Listening {
                locked: false,
                command,
                partial: words.into(),
            };
            s.set_pill_state(listen(false, ""));
            s.sync_visibility();
            let mut rt = runtime(s);
            rt.poll = Some(PillOverlayState::poll);
            rt.frame(0.0);
            assert_eq!(rt.state.drawn.get()[2], MATRIX_SIZE.0);
            assert!(rt.find("live-words-clip").is_none());
            rt.update(|s, _| s.set_pill_state(listen(false, "Review these changes")));
            rt.frame(0.0);
            rt.frame(0.06);
            let growing = rt.state.drawn.get()[2];
            rt.frame(0.4);
            let width = rt.state.drawn.get()[2];
            assert!(
                MATRIX_SIZE.0 < growing && growing < width,
                "{pinned}: {growing} → {width}"
            );
            assert!(rt.find("live-words-clip").is_some());
            assert!(rt.find("voice-matrix").is_some());
            assert_eq!(rt.state.uniforms(PILL_SURFACE, 1.0).bands[VOICE_BANDS], 0.0);
            rt.update(|s, _| s.set_pill_state(listen(true, "Review these changes")));
            rt.frame(0.0);
            assert!(rt.find("live-words-clip").is_none());
            rt.frame(0.4);
            assert_eq!(rt.state.drawn.get()[2], MATRIX_SIZE.0);
            assert_eq!(rt.state.uniforms(PILL_SURFACE, 1.0).bands[VOICE_BANDS], 1.0);
        }
    }

    #[test]
    fn transcript_only_does_not_replace_the_command_matrix() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.listening = ListeningStyle::Transcript;
        s.set_pill_state(PillState::Listening {
            locked: true,
            command: true,
            partial: "Open Spotify".into(),
        });
        let rt = runtime(s);
        assert!(rt.find("voice-matrix").is_some());
        assert!(rt.find("live-words-clip").is_none());
        assert_eq!(rt.state.drawn.get()[2], MATRIX_SIZE.0);
    }

    #[test]
    fn long_partials_never_crowd_out_the_hare_or_lock_or_resize_matrix_only() {
        use ListeningStyle::{Both, Matrix, Transcript};
        for (style, holographic, words) in [
            (Matrix, true, false),
            (Matrix, false, false),
            (Both, true, true),
            (Transcript, true, true),
        ] {
            let mut s = PillOverlayState::new(false, PillCallbacks::default());
            s.listening = style;
            s.holographic = holographic;
            s.set_pill_state(PillState::Listening {
                locked: true,
                command: false,
                partial: "Still speaking ".repeat(30),
            });
            let rt = runtime(s);
            let [_, _, width, height] = rt.state.uniforms(PILL_SURFACE, 1.0).size;
            if words {
                assert!(width > MATRIX_SIZE.0 && width <= CAPSULE_MAX);
            } else {
                assert_eq!((width, height), MATRIX_SIZE);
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
        artifacts
            .report
            .attempts
            .push(haste_core::storage::events::Attempt {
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
            command: false,
            partial: "hello".into(),
        });
        s.set_pill_state(PillState::Idle);
        assert!(!s.expire(start + Duration::from_secs(60)));
        assert!(s.is_visible() && s.holo_mode() == HoloMode::Working);
        assert_eq!(s.capsule_tasks()[0].id, 4);
    }

    #[test]
    fn reply_holds_for_three_seconds_without_delaying_new_speech_or_hiding_tasks() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let start = Instant::now();
        s.set_pill_state(crate::preview::example_reply());
        let deadline = s.auto_hide_at.unwrap();
        assert!(deadline >= start + Duration::from_secs(3));
        assert!(deadline <= Instant::now() + Duration::from_secs(3));
        s.set_pill_state(PillState::Idle);
        assert!(!s.expire(deadline - Duration::from_millis(1)));
        assert!(matches!(s.state, PillState::Reply { .. }));
        s.set_tasks(vec![task(7, false)]);
        s.expand(true);
        assert!(s.expire(deadline));
        assert!(s.is_visible() && s.expanded);
        assert!(matches!(s.state, PillState::Idle));

        s.set_pill_state(crate::preview::example_reply());
        s.set_pill_state(PillState::Listening {
            locked: false,
            command: false,
            partial: String::new(),
        });
        assert!(!s.expire(Instant::now() + Duration::from_secs(60)));
        assert!(matches!(s.state, PillState::Listening { .. }));
    }

    #[test]
    fn answer_wraps_unbroken_text_and_scrolls_to_the_end_with_actions_in_reach() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let body = format!("A long identifier:\n{}\nLast line.", "K".repeat(1600));
        s.set_pill_state(PillState::Answer { text: body.clone() });
        assert!(s.expanded && s.auto_hide_at.is_none());
        let mut rt = runtime(s);
        let answer = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some("answer-text"))
            .unwrap();
        assert_eq!(answer.text.as_deref(), Some(body.as_str()));
        let ([_, _, width, height], _) = rt.presented("reading-scroll").unwrap();
        let [text_width, text_height] = answer.text_size.unwrap();
        assert!(text_width <= width && text_height > height);
        let copy = rt.find("answer-copy").unwrap();
        let (x, y) = rt.find("reading-scroll").unwrap();
        let (_, range) = rt.scroll_max_f64("reading-scroll").unwrap();
        assert!(range >= f64::from(text_height - height), "range {range}");
        rt.pointer_move(x, y);
        rt.wheel(x, y, -text_height);
        rt.frame(1.0 / 60.0);
        let (_, offset) = rt.scroll_offset_f64("reading-scroll").unwrap();
        assert_eq!(offset, range, "wheel at {x}, {y}");
        assert_eq!(rt.scroll_at_bottom("reading-scroll"), Some(true));
        assert_eq!(rt.find("answer-copy"), Some(copy));
        rt.click("pill-expand");
        assert!(!rt.state.expanded && rt.state.is_visible());
        rt.click("pill-expand");
        assert!(rt.state.expanded && rt.state.auto_hide_at.is_none());
        rt.click("pill-dismiss");
        assert!(!rt.state.is_visible());
    }

    #[test]
    fn dismissing_a_reader_restores_only_current_approval_controls() {
        let (tx, commands) = std::sync::mpsc::channel();
        let mut s = PillOverlayState::new(
            false,
            PillCallbacks {
                on_command: Arc::new(move |command| tx.send(command).unwrap()),
                ..Default::default()
            },
        );
        s.set_tasks(vec![task(1, false)]);
        s.set_pill_state(crate::preview::example_answer());
        s.expand(true);
        let mut rt = runtime(s);
        rt.click("pill-tasks");
        assert!(rt.find("select-1").is_some());
        rt.click("pill-expand");
        assert!(rt.find("answer-text").is_some());
        let mut pending = task(2, false);
        pending.approval = Some("Submit the build?".into());
        rt.state.set_tasks(vec![pending]);
        rt.click("pill-dismiss");
        assert!(rt.find("select-1").is_none());
        rt.click("approve-2");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Decide(2, true))
        ));
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn discover_opens_immediately_and_dismisses_back_to_the_pin() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.set_pill_state(PillState::Discover);
        s.set_tasks(Vec::new());
        let mut rt = runtime(s);
        assert!(rt.find("discover-panel").is_some());
        assert!(!rt.state.expire(Instant::now() + Duration::from_secs(60)));
        rt.click("pill-dismiss");
        assert!(rt.state.idle_capsule());
        assert!(!rt.state.expanded && rt.state.pinned);
    }

    #[test]
    fn idle_menu_actions_close_the_drawer_and_only_auto_hide_unpins() {
        let (settings, opened) = std::sync::mpsc::channel();
        let (pin, changed) = std::sync::mpsc::channel();
        let callbacks = PillCallbacks {
            on_open_settings: Arc::new(move || settings.send(()).unwrap()),
            on_pin_changed: Arc::new(move |value| pin.send(value).unwrap()),
            ..Default::default()
        };
        let open_menu = || {
            let mut s = PillOverlayState::new(true, callbacks.clone());
            s.expand(true);
            runtime(s)
        };
        let mut rt = open_menu();
        rt.click("menu-settings");
        assert_eq!(opened.try_recv(), Ok(()));
        assert!(!rt.state.expanded && rt.state.pinned);
        assert!(changed.try_recv().is_err());

        let mut rt = open_menu();
        rt.click("menu-auto-hide");
        assert_eq!(changed.try_recv(), Ok(false));
        assert!(!rt.state.expanded && !rt.state.is_visible());
        assert!(opened.try_recv().is_err());
    }

    #[test]
    fn idle_menu_hits_follow_the_opening_edge_and_yield_to_new_tasks() {
        for (offset, above) in [(0.0, true), (-610.0, false)] {
            let mut s = PillOverlayState::new(true, PillCallbacks::default());
            s.work_area = Some(WorkArea {
                left: 0.0,
                top: 0.0,
                width: 1080.0,
                height: 720.0,
                inset: 6.0,
                dock: None,
                #[cfg(target_os = "macos")]
                screen_height: 720.0,
                contain_host: false,
                origin: (0, 0),
                scale: 1.0,
            });
            s.drag_offset.1 = offset;
            let mut rt = runtime(s);
            // Click the painted wing, not the center of a named control.
            let [left, top, width, height] = rt.state.drawn.get();
            let x = left + width * 0.5 + 4.0;
            let y = if above { top + 6.0 } else { top + height - 6.0 };
            rt.pointer_move(x, y);
            rt.frame(0.0);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
            let s = &mut rt.state;
            assert!(s.expanded && s.panel == Panel::Menu);
            s.settle_geometry();
            let [_, y, _, h] = s.drawn.get();
            let top = s.panel_top();
            assert!(if above {
                top + s.panel_height() < y
            } else {
                top > y + h
            });
            let mid = PILL_SURFACE.0 * 0.5;
            for row in [0.5, 1.5] {
                let y = top + MENU_PAD + MENU_ROW * row;
                assert!(s.contains_pointer((mid, y)));
                assert!(!s.contains_pointer((mid + menu_width() * 0.5 + 1.0, y)));
            }
            assert!(!s.dismiss_from(Some((mid, y + h * 0.5))));
            assert!(s.dismiss_from(Some((0.0, 0.0))) && !s.expanded);
            s.expand(true);
            assert!(s.dismiss_from(None) && !s.expanded);
            s.expand(true);
            s.set_tasks(vec![task(1, false)]);
            assert!(!s.expanded);
            s.expand(true);
            assert!(s.expanded && s.panel == Panel::Tasks);
        }
    }

    #[test]
    fn dismissing_an_error_does_not_wait_for_the_reading_deadline() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Error {
            message: "Dictation saved\nSelect a text box and paste.".into(),
        });
        s.sync_visibility();
        let mut rt = runtime(s);
        rt.click("dismiss-error");
        assert!(matches!(rt.state.state, PillState::Idle));
        assert!(!rt.state.is_visible());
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
        rt.frame(0.5);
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
            command: false,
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
            command: false,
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
        assert!(rt.find("select-9").unwrap().1 < y);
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

    #[cfg(target_os = "macos")]
    #[test]
    fn plan_buttons_only_answer_the_current_prompt_and_stop_only_targets_live_work() {
        let (tx, commands) = std::sync::mpsc::channel();
        let mut s = PillOverlayState::new(
            false,
            PillCallbacks {
                on_command: Arc::new(move |command| tx.send(command).unwrap()),
                ..Default::default()
            },
        );
        let plan = |s: &mut PillOverlayState, id| {
            let mut request = task(id, false);
            let action = "Plan: Test the new layout.".to_string();
            request.approval = Some(action.clone());
            s.set_tasks(vec![request]);
            s.set_pill_state(PillState::NeedsApproval { action });
        };
        plan(&mut s, 3);
        let mut rt = runtime(s);
        let (x, y) = rt.find("approve-3").unwrap();
        rt.pointer_down(x, y);
        rt.update(|s, _| plan(s, 4));
        rt.frame(0.0);
        rt.pointer_up(x, y);
        assert!(commands.try_recv().is_err());
        rt.click_by_role("button", "Decline");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Decide(4, false))
        ));
        rt.update(|s, _| plan(s, 5));
        rt.frame(0.0);
        rt.click_by_role("button", "Accept");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Decide(5, true))
        ));
        rt.update(|s, _| {
            s.set_tasks(vec![task(6, false)]);
            s.set_pill_state(PillState::Thinking);
        });
        rt.frame(0.0);
        rt.click("pill-stop-6");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StopTask(6))
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reviewing_a_result_opens_the_completed_receipt_not_another_task() {
        let (tx, opened) = std::sync::mpsc::channel();
        let mut pill = PillOverlayState::new(
            false,
            PillCallbacks {
                on_open_activity: Arc::new(move |id| tx.send(id).unwrap()),
                ..Default::default()
            },
        );
        pill.set_activity_target(Some("haste:receipt".into()));
        pill.set_tasks(vec![task(12, false)]);
        pill.set_pill_state(PillState::Thinking);
        pill.set_activity_target(None);
        pill.set_tasks(vec![]);
        pill.set_pill_state(PillState::Done {
            summary: "Finished\nThe folder is ready.".into(),
            artifacts: Default::default(),
        });
        let mut rt = runtime(pill);
        rt.click("dispatch-review");
        assert_eq!(opened.try_recv().unwrap().as_deref(), Some("haste:receipt"));
    }

    #[test]
    fn a_question_never_offers_a_binary_decision() {
        let (tx, commands) = std::sync::mpsc::channel();
        let mut s = PillOverlayState::new(
            false,
            PillCallbacks {
                on_command: Arc::new(move |command| tx.send(command).unwrap()),
                ..Default::default()
            },
        );
        let mut question = task(7, false);
        let action = "Which folder?".to_string();
        question.approval = Some(action.clone());
        question.choices = vec!["Project".into(), "Last used".into()];
        s.set_tasks(vec![question]);
        s.set_pill_state(PillState::NeedsApproval { action });
        let mut rt = runtime(s);
        assert!(rt.find("approve-7").is_none() && rt.find("deny-7").is_none());
        #[cfg(target_os = "macos")]
        {
            assert!(rt.find("dispatch-activity").is_some());
            rt.click("pill-stop-7");
            assert!(matches!(
                commands.try_recv(),
                Ok(SessionCommand::StopTask(7))
            ));
        }
        #[cfg(not(target_os = "macos"))]
        {
            rt.click("choice-7-1");
            assert!(matches!(
                commands.try_recv(),
                Ok(SessionCommand::Choose(7, 1))
            ));
        }
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn long_approvals_scroll_through_the_complete_prompt_before_the_decision() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let mut pending = task(8, false);
        let action = format!("Post to https://example.org/{}?", "a".repeat(1600));
        pending.approval = Some(action.clone());
        s.set_tasks(vec![pending]);
        s.set_pill_state(PillState::NeedsApproval { action });
        let mut rt = runtime(s);
        let (x, y) = rt.find("task-list").unwrap();
        let (_, range) = rt.scroll_max_f64("task-list").unwrap();
        assert!(range > 0.0);
        rt.wheel(x, y, -(range as f32 + 1.0));
        rt.frame(1.0 / 60.0);
        let ([_, top, _, height], _) = rt.presented("task-list").unwrap();
        let (_, approve_y) = rt.find("approve-8").unwrap();
        assert!((top..top + height).contains(&approve_y));
    }

    #[test]
    fn reduced_motion_expands_away_from_the_screen_edge_and_closes_in_one_frame() {
        for (y, direction) in [(0.0, -1.0), (-610.0, 1.0)] {
            let mut s = PillOverlayState::new(true, PillCallbacks::default());
            s.work_area = Some(WorkArea {
                left: 0.0,
                top: 0.0,
                width: 1080.0,
                height: 720.0,
                inset: 6.0,
                dock: None,
                #[cfg(target_os = "macos")]
                screen_height: 720.0,
                contain_host: false,
                origin: (0, 0),
                scale: 1.25,
            });
            s.drag_offset.1 = y;
            s.sync_visibility();
            s.reduce_motion = true;
            s.set_pill_state(PillState::Discover);
            assert!(!s.step_motion(0.0));
            assert_eq!(s.motion.content.get(), 1.0);
            let size = s.surface_size();
            let u = s.uniforms(size, 1.25);
            assert_eq!(u.join[1], direction);
            assert_eq!(s.clamped(s.drag_offset), s.drag_offset);
            s.expand(false);
            assert!(!s.step_motion(0.01));
            assert_eq!(s.surface_size(), PILL_SURFACE);
        }
    }

    #[test]
    fn drawer_reverses_without_relocating_the_pill_or_reviving_a_removed_task() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.work_area = Some(WorkArea {
            left: 0.0,
            top: 0.0,
            width: 1280.0,
            height: 240.0,
            inset: 6.0,
            dock: None,
            #[cfg(target_os = "macos")]
            screen_height: 240.0,
            contain_host: false,
            origin: (0, 0),
            scale: 1.0,
        });
        // A short work area forces the anchored pill to yield some space.
        s.drag_offset.1 = -70.0;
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
    fn a_short_work_area_scrolls_above_the_pill_without_moving_its_resting_point() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        let area = WorkArea {
            left: 0.0,
            top: 0.0,
            width: 800.0,
            height: 360.0,
            inset: 16.0,
            dock: None,
            #[cfg(target_os = "macos")]
            screen_height: 360.0,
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
        s.settle_geometry();
        let (x, y) = s.clamped(s.drag_offset);
        let top = area.height - s.surface_size().1 + y;
        assert!(top >= 0.0 && top + s.surface_size().1 <= area.height);
        assert!(area.width * 0.5 + x + PILL_SURFACE.0 * 0.5 <= area.width);
        assert!(area.width * 0.5 + x + MAX_WIDTH * 0.5 <= area.width - area.inset);
        assert!(top + s.panel_top() + s.panel_height() <= area.height - area.inset);
        assert!(top + s.drawn.get()[1] >= area.inset);
        let center = PILL_SURFACE.0 * 0.5;
        assert!(s.contains_pointer((center, s.panel_top() + HEADER)));
        assert!(s.contains_pointer((center, s.panel_top() + s.panel_height() + NECK * 0.5)));
        let left = center - MAX_WIDTH * 0.5;
        assert!(!s.contains_pointer((left + 24.0, s.panel_top() + s.panel_height() + NECK * 0.5)));
        assert!(!s.contains_pointer((left, s.panel_top())));
        s.set_tasks(Vec::new());
        assert!(!s.is_visible());
        assert_eq!(s.clamped(s.drag_offset), resting);
    }
}
