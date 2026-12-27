use super::*;
use crate::holo_painter::HoloUniforms;
use haste_core::hotkey::shortcut_label;
use haste_core::session::SessionCommand;
use haste_core::voice::{VoiceLevel, VOICE_BANDS};
use rune::Live;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[cfg(target_os = "macos")]
const IDLE: f32 = 142.0;
#[cfg(target_os = "macos")]
const LISTENING: f32 = 238.0;
#[cfg(target_os = "macos")]
const HEIGHT: f32 = 58.0;

#[cfg(target_os = "macos")]
fn dimensions(tab: Tab, compact: bool) -> (f32, f32, f32) {
    if tab == Tab::Home && compact {
        (196.0, 296.0, 70.0)
    } else if tab == Tab::Home {
        (240.0, 352.0, 92.0)
    } else {
        (IDLE, LISTENING, HEIGHT)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Recording {
    pub locked: bool,
    pub command: bool,
}

pub(crate) struct Mercury {
    pub commands: Option<mpsc::UnboundedSender<SessionCommand>>,
    pub recording: Option<Recording>,
    pub level: VoiceLevel,
    pub pose: crate::hare::Pose,
    pub playback: crate::hare::Playback,
    pub focused: bool,
    pub system_reduce_motion: bool,
    on_screen: bool,
    rect: Live<[f32; 4]>,
    #[cfg(target_os = "macos")]
    card: Live<[f32; 4]>,
    #[cfg(target_os = "macos")]
    compact: std::cell::Cell<bool>,
    #[cfg(target_os = "macos")]
    pub floating: Option<rune::OverlayHandle<crate::pill::PillOverlayState>>,
    #[cfg(target_os = "macos")]
    pub escape: Option<mpsc::WeakUnboundedSender<haste_core::hotkey::HotkeyEvent>>,
    #[cfg(target_os = "macos")]
    pub embedded: bool,
    #[cfg(target_os = "macos")]
    pub feedback: Option<crate::pill::companion::Feedback>,
    #[cfg(target_os = "macos")]
    transfer: crate::pill::motion::Mercury,
    appearance: std::cell::Cell<(bool, bool, bool, bool)>,
    #[cfg(target_os = "macos")]
    hovered: bool,
    #[cfg(target_os = "macos")]
    pointer: f32,
    #[cfg(target_os = "macos")]
    second: Option<u64>,
    #[cfg(target_os = "macos")]
    controls: bool,
    #[cfg(target_os = "macos")]
    stopping: Option<u64>,
    #[cfg(target_os = "macos")]
    draft: Option<(u64, TextEdit)>,
}

impl Default for Mercury {
    fn default() -> Self {
        Self {
            commands: None,
            recording: None,
            level: VoiceLevel::default(),
            pose: Default::default(),
            playback: Default::default(),
            focused: false,
            system_reduce_motion: false,
            on_screen: false,
            rect: Live::new([0.0; 4]),
            #[cfg(target_os = "macos")]
            card: Live::new([0.0; 4]),
            #[cfg(target_os = "macos")]
            compact: std::cell::Cell::new(false),
            #[cfg(target_os = "macos")]
            floating: None,
            #[cfg(target_os = "macos")]
            escape: None,
            #[cfg(target_os = "macos")]
            embedded: false,
            #[cfg(target_os = "macos")]
            feedback: None,
            #[cfg(target_os = "macos")]
            transfer: crate::pill::motion::Mercury::new(IDLE, LISTENING),
            appearance: std::cell::Cell::new((false, true, true, false)),
            #[cfg(target_os = "macos")]
            hovered: false,
            #[cfg(target_os = "macos")]
            pointer: 0.0,
            #[cfg(target_os = "macos")]
            second: None,
            #[cfg(target_os = "macos")]
            controls: false,
            #[cfg(target_os = "macos")]
            stopping: None,
            #[cfg(target_os = "macos")]
            draft: None,
        }
    }
}

pub(crate) fn mounted(s: &SettingsState) -> bool {
    s.settings.first_run_complete && (cfg!(target_os = "macos") || s.tab == Tab::Home)
}

#[cfg(target_os = "macos")]
pub(crate) fn sync_host(s: &mut SettingsState, visible: bool) {
    let active = visible && s.mercury.focused && mounted(s);
    s.sync_machine_voice(active);
    let m = &mut s.mercury;
    if active == m.embedded {
        return;
    }
    let (Some(pill), Some(link)) = (&m.floating, &s.desktop) else {
        return;
    };
    m.embedded = active;
    if !active {
        m.controls = false;
        m.stopping = None;
        m.hovered = false;
        m.feedback = None;
    }
    let host = active.then(|| link.app.clone());
    pill.update(move |st, _| st.handoff(host));
}

pub(crate) fn poll(s: &mut SettingsState, clock: f64, tx: &mut Tx) -> bool {
    #[cfg(target_os = "macos")]
    sync_host(s, tx.window_visible());
    let visible = mounted(s) && s.mercury.visible() && tx.window_visible();
    let m = &mut s.mercury;
    let active = visible && !s.settings.pill.reduce_motion && !m.system_reduce_motion;
    m.playback
        .poll(m.pose.with_tasks(&s.tasks), clock, active, tx);
    #[cfg(target_os = "macos")]
    {
        const ELAPSED: rune::WakeKey = rune::WakeKey::new(3);
        const RESULT: rune::WakeKey = rune::WakeKey::new(4);
        let recording = m.recording.is_some();
        let (idle, listening, _) = dimensions(s.tab, m.compact.get());
        m.transfer.set_widths(idle, listening);
        if m.transfer.step(
            clock,
            Some(recording),
            active && m.hovered && !recording,
            !active,
        ) {
            tx.wake_after(Duration::ZERO);
        }
        let mut redraw = false;
        if visible
            && (s.tab == Tab::Activity
                || (s.tab == Tab::Home && m.card.get()[2] > 0.0 && !recording))
        {
            let interval = if s.tab == Tab::Home { 60 } else { 1 };
            let next = (clock as u64 / interval + 1) * interval;
            if m.second != Some(next) {
                redraw = m.second.replace(next).is_some();
                tx.wake_at_key(ELAPSED, next as f64);
            }
        } else if m.second.take().is_some() {
            tx.cancel_wake(ELAPSED);
        }
        if let Some(deadline) = m.feedback.as_ref().and_then(|f| f.deadline) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                m.clear_feedback();
                redraw = true;
            } else {
                tx.wake_after_key(RESULT, left);
            }
        }
        if m.stopping
            .is_some_and(|id| !s.tasks.iter().any(|task| task.id == id && !task.stopping))
        {
            m.stopping = None;
        }
        redraw
    }
    #[cfg(not(target_os = "macos"))]
    false
}

impl Mercury {
    #[cfg(target_os = "macos")]
    pub(crate) fn close_controls(&mut self) {
        self.controls = false;
        self.stopping = None;
        self.draft = None;
    }

    pub(crate) fn visible(&self) -> bool {
        self.focused && self.on_screen
    }

    // Match the floating shader's logical points at the companion's scale.
    pub(crate) fn uniforms(&self, size: (u32, u32), scale: f32, reduced: bool) -> HoloUniforms {
        let [x, y, w, h] = self.rect.get();
        let recording = self.recording.is_some();
        #[cfg(target_os = "macos")]
        let zoom = h.max(1.0) / 38.0;
        #[cfg(not(target_os = "macos"))]
        let zoom = 2.0;
        let (pearl, foil, matrix, disabled) = self.appearance.get();
        let mercury = [f32::from(!recording), 0.0, 0.0, 0.0];
        let reveal = f32::from(recording);
        #[cfg(target_os = "macos")]
        let (mercury, reveal) = if self.visible() && !reduced {
            (
                [
                    1.0 - self.transfer.activation,
                    self.transfer.highlight(),
                    self.pointer,
                    0.0,
                ],
                self.transfer.reveal(),
            )
        } else {
            (mercury, reveal)
        };
        let px = scale * zoom;
        let (panel, join) = ([0.0; 4], [0.0; 4]);
        #[cfg(target_os = "macos")]
        let (panel, join) = {
            let [left, top, width, height] = self.card.get();
            if width > 0.0 && height > 0.0 {
                (
                    [
                        (left + width * 0.5 - x - w * 0.5) / zoom,
                        (top + height * 0.5 - y - h * 0.5) / zoom,
                        width / zoom,
                        height / zoom,
                    ],
                    [1.0, 1.0, 28.0 / zoom, w * 0.82 / zoom],
                )
            } else {
                (panel, join)
            }
        };
        let mut bands = [0.0; 28];
        if let Some(mode) = self.recording {
            for (to, from) in bands.iter_mut().zip(self.level.bands) {
                *to = if reduced {
                    self.level.amplitude
                } else {
                    from as f32 / 255.0
                };
            }
            bands[VOICE_BANDS] = f32::from(mode.command);
        }
        HoloUniforms {
            size: [size.0 as f32 / px, size.1 as f32 / px, w / zoom, h / zoom],
            geom: [
                (x + w * 0.5) / zoom,
                (y + h * 0.5) / zoom,
                h / (2.0 * zoom),
                px,
            ],
            anim: [
                1.6,
                self.level.amplitude,
                if !foil {
                    0.0
                } else if !matrix {
                    1.0
                } else if reduced {
                    3.0
                } else {
                    2.0
                },
                if disabled { 0.45 } else { 1.0 },
            ],
            weights: [0.0; 4],
            matrix: [14.0, 0.0, 4.0, reveal],
            bands,
            panel,
            join,
            mercury,
            hare: self.pose.sample(0.0, reduced),
            slot: [0.0, 0.0, 0.0, f32::from(pearl)],
        }
    }

    fn send(&self, command: SessionCommand) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(command);
        }
    }
}

pub(super) fn status(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let color = if s.paused {
        k.c.text_faint
    } else if s.mercury.recording.is_some() {
        k.c.text_accent
    } else if s.voice_ready() {
        p.success()
    } else {
        k.c.text_muted
    };
    let mut line = row()
        .center_y()
        .gap(9.0)
        .child(el().size(7.0, 7.0).radius(4.0).fill(color))
        .child(
            text(s.voice_status())
                .font(k.ty.ui_medium)
                .color(k.c.text_muted),
        );
    if s.voice_ready() && !s.preview {
        line = line.child(p.button(app_label!("Pause "), |s| s.pause_voice(true)));
    }
    line
}

#[cfg(not(target_os = "macos"))]
fn home_pill(s: &SettingsState, p: Paint) -> (El, &'static str) {
    let k = p.k;
    s.mercury.appearance.set((!k.dark, true, true, false));
    let recording = s.mercury.recording;
    let label = match recording {
        Some(Recording { locked: true, .. }) => "Click to finish",
        Some(_) => "Release to finish",
        None if !s.tasks.is_empty() || !s.activity.is_empty() => "Check the floating pill",
        None if !s.voice_ready() => "Voice setup",
        None => "Click to speak",
    };
    let mut pill = rune::effect(crate::pill::HOLO_EFFECT_MARK)
        .key(if recording.is_some() {
            "home-stop"
        } else {
            "home-talk"
        })
        .size(if recording.is_some() { 320.0 } else { 208.0 }, 80.0)
        .drawn_rect_into(&s.mercury.rect)
        .on_visible(|s: &mut SettingsState, visible, tx| {
            s.mercury.on_screen = visible;
            tx.live_only();
            tx.request_poll();
        })
        .radius(40.0)
        .label(label);
    if recording.is_some_and(|r| r.locked)
        || (recording.is_none() && s.voice_ready() && s.tasks.is_empty() && s.activity.is_empty())
    {
        pill = pill
            .role("button")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .focus_ring(2.0, 3.0, k.c.border_focus)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                if s.mercury.recording != recording {
                    return;
                }
                if recording.is_some() {
                    s.mercury.send(SessionCommand::StopListening);
                } else if s.voice_ready() && s.tasks.is_empty() && s.activity.is_empty() {
                    // Home has focus, not a text field. Never paste into the app behind it.
                    s.mercury
                        .send(SessionCommand::StartListening { command: true });
                }
            });
    }
    (pill, label)
}

pub(super) fn page(s: &SettingsState, p: Paint, _reduced: bool, _size: (f32, f32)) -> El {
    let k = p.k;
    let recording = s.mercury.recording;
    #[cfg(target_os = "macos")]
    {
        let m = &s.mercury;
        let compact = _size.1 < 740.0;
        m.compact.set(compact);
        let width = _size.0 - sidebar_width(s);
        let available = (_size.1 - 108.0).max(0.0);
        if let Some(r) = recording.filter(|_| s.mic.mode.is_none()) {
            let words = m
                .feedback
                .as_ref()
                .filter(|note| {
                    note.partial
                        && !r.command
                        && s.settings.pill.listening != haste_core::storage::ListeningStyle::Matrix
                })
                .map(|note| note.body.as_str());
            let transcript = if r.command {
                Some(
                    text("Command")
                        .role("heading")
                        .font(TextStyle::new(21.0, 610.0))
                        .color(k.c.text_base),
                )
            } else {
                words.map(|words| {
                    text(words)
                        .key("live-dictation")
                        .w_full()
                        .font(TextStyle::new(18.0, 440.0).lh(26.0))
                        .color(k.c.text_base)
                        .align(rune::Align::Center)
                        .wrap_anywhere()
                })
            }
            .map(|line| {
                col()
                    .key("home-listening")
                    .max_h(184.0)
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec { stick_bottom: true })
                    .child(col().items_center().py(20.0).child(line))
            });
            return connected(
                s,
                p,
                _reduced,
                560.0,
                available,
                transcript,
                "Escape to cancel",
            );
        }
        if !m.controls
            && m.feedback.is_none()
            && s.tasks.is_empty()
            && s.activity.is_empty()
            && s.voice_ready()
            && s.hotkey_error.is_none()
            && s.permission_needed().is_none()
        {
            if let Some((width, height, content)) =
                crate::activity::home_card(s, p, width, available, compact)
            {
                return connected(s, p, _reduced, width, height, Some(content), &shortcuts(s));
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let (pill, label) = home_pill(s, p);
    #[cfg(target_os = "macos")]
    let (pill, label) = (mercury(s, p, _reduced), mercury_label(s));
    let mut content = col()
        .key("home-content")
        .grow(1.0)
        .min_h(0.0)
        .px(32.0)
        .py(16.0)
        .items_center()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(spacer());
    #[cfg(not(target_os = "macos"))]
    if let Some(task) = s
        .tasks
        .iter()
        .find(|t| t.selected)
        .or_else(|| s.tasks.first())
    {
        content = content
            .child(
                p.surface("current")
                    .w(480.0)
                    .padding(20.0)
                    .gap(6.0)
                    .child(p.value(&task.title))
                    .child(p.caption(task.approval.as_deref().unwrap_or(&task.activity))),
            )
            .child(el().h(34.0));
    }
    content = content.child(pill).child(
        text(label)
            .pt(24.0)
            .font(TextStyle::new(19.0, 580.0))
            .color(k.c.text_base),
    );
    if recording.is_some()
        || (s.voice_ready() && s.hotkey_error.is_none() && s.permission_needed().is_none())
    {
        let hint = match recording {
            Some(_) => "Escape to cancel".to_string(),
            None => shortcuts(s),
        };
        content = content.child(text(hint).pt(9.0).font(k.ty.ui).color(k.c.text_muted));
    } else if s.activity.is_empty() {
        content = content
            .child(el().h(12.0))
            .child(pages::voice_card(s, p).w_full().max_w(600.0));
    }
    content.w_full().pb(48.0).child(spacer())
}

fn shortcuts(s: &SettingsState) -> String {
    format!(
        "{} to dictate in a text field   ·   {} for commands",
        shortcut_label(&s.settings.talk_hotkey),
        shortcut_label(&s.settings.command_hotkey)
    )
}

#[cfg(target_os = "macos")]
fn connected(
    s: &SettingsState,
    p: Paint,
    reduced: bool,
    width: f32,
    height: f32,
    content: Option<El>,
    hint: &str,
) -> El {
    let compact = s.mercury.compact.get();
    let (_, _, cap) = dimensions(Tab::Home, compact);
    let inset = if compact { 28.0 } else { 39.0 };
    let mut panel = col()
        .key("home-card")
        .drawn_rect_into(&s.mercury.card)
        .w(width)
        .min_h(0.0)
        .px(inset)
        .child(
            col()
                .h(if compact { 54.0 } else { 66.0 })
                .items_center()
                .child(
                    text(mercury_label(s))
                        .font(TextStyle::new(if compact { 16.0 } else { 19.0 }, 610.0))
                        .color(p.k.c.text_base),
                )
                .child(
                    text(hint)
                        .pt(4.0)
                        .font(p.k.ty.ui)
                        .color(p.k.c.text_muted)
                        .align(rune::Align::Center),
                ),
        );
    if let Some(content) = content {
        panel = panel
            .child(el().h(p.hair).fill(p.k.c.border_base))
            .child(content);
    }
    if s.mercury.recording.is_none() {
        panel = panel.h((height - cap).max(0.0));
    }
    col()
        .key("home-content")
        .min_h(0.0)
        .grow(1.0)
        .w_full()
        .center()
        .pb(if compact { 16.0 } else { 40.0 })
        .child(mercury(s, p, reduced))
        .child(panel)
}

#[cfg(target_os = "macos")]
impl Mercury {
    fn clear_feedback(&mut self) {
        if let (Some(pill), Some(note)) = (&self.floating, self.feedback.take()) {
            let revision = note.revision;
            pill.update(move |s, _| s.dismiss_feedback(revision));
        }
    }

    fn toggle_controls(&mut self) {
        self.controls = !self.controls;
        self.stopping = None;
    }

    pub(crate) fn tasks_finished(&mut self) {
        self.controls = false;
        self.draft = None;
        self.stopping = None;
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn dismiss(s: &mut SettingsState) -> bool {
    let m = &mut s.mercury;
    if m.recording.is_some() {
        // Use the global shortcut's discard path, not SessionCommand::Cancel:
        // the latter also cancels all live tasks.
        if s.mic.mode.is_some() {
            s.stop_preview();
        } else if s.preview {
            m.send(SessionCommand::Cancel);
        } else if let Some(tx) = m.escape.as_ref().and_then(|weak| weak.upgrade()) {
            let _ = tx.send(haste_core::hotkey::HotkeyEvent::Cancel);
        } else {
            return false;
        }
        return true;
    }
    if m.stopping.take().is_some() {
        return true;
    }
    if m.controls && m.draft.take().is_some() {
        return true;
    }
    if m.controls {
        m.controls = false;
        return true;
    }
    if m.feedback.is_some() {
        m.clear_feedback();
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
fn mercury_label(s: &SettingsState) -> &'static str {
    match s.mercury.recording {
        Some(_) if s.mic.mode.is_some() => "Microphone test",
        Some(Recording { locked: true, .. }) => "Click to finish",
        Some(_) => "Release to finish",
        None if s.mercury.controls => "Hide controls",
        None if !s.tasks.is_empty() => "Show tasks",
        None if s.paused => "Resume voice",
        None if !s.voice_ready() => s.voice_status(),
        None => "Click to speak",
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn mercury(s: &SettingsState, p: Paint, reduced: bool) -> El {
    use haste_core::storage::ListeningStyle;
    let m = &s.mercury;
    let recording = m.recording;
    let config = &s.settings.pill;
    let matrix = config.holographic
        && (recording.is_some_and(|r| r.command)
            || config.listening != ListeningStyle::Transcript
            || s.mic.mode.is_some());
    let remote = s.remote_machine();
    let disabled = remote && recording.is_none() && !s.machine_online();
    m.appearance
        .set((!p.k.dark, config.holographic, matrix, disabled));
    let tasks = !remote && !s.tasks.is_empty();
    let label = if remote && recording.is_none() {
        if !s.machine_online() {
            "Voice unavailable"
        } else {
            "Record a status request"
        }
    } else {
        mercury_label(s)
    };
    m.card.set([0.0; 4]);
    let (idle, listening, height) = dimensions(s.tab, m.compact.get());
    let mut pill = rune::effect(crate::pill::HOLO_EFFECT_MARK)
        .key(if recording.is_some() {
            "home-stop"
        } else {
            "home-talk"
        })
        .h(height)
        .radius(height * 0.5)
        .drawn_rect_into(&m.rect)
        .label(label)
        .on_visible(|s: &mut SettingsState, visible, tx| {
            s.mercury.on_screen = visible;
            tx.live_only();
            tx.request_poll();
        });
    if !m.visible() || reduced {
        // The first layout and offscreen renderer have no animation clock.
        m.transfer
            .width
            .set(if recording.is_some() { listening } else { idle });
    }
    pill = pill.live_width(&m.transfer.width);
    if recording.is_none() {
        pill = pill
            .on_secondary_press(|s: &mut SettingsState, _, _| {
                if !s.remote_machine() {
                    s.mercury.toggle_controls();
                }
            })
            .on_hover_change(|s: &mut SettingsState, inside, tx| {
                s.mercury.hovered = inside;
                tx.live_only();
                tx.request_poll();
            })
            .on_pointer_move_local(move |s: &mut SettingsState, point, tx| {
                s.mercury.pointer = (2.0 * point.x / idle - 1.0).clamp(-1.0, 1.0);
                tx.live_only();
            });
    }
    if recording.is_some_and(|r| r.locked) {
        pill = pill.child(
            el().pin(Some(height * 0.76), Some(height * 0.67), None, None)
                .size(8.0, 8.0)
                .radius(4.0)
                .fill(p.k.c.text_accent)
                .label("Hands-free"),
        );
    }
    if recording.is_some_and(|r| r.locked)
        || (recording.is_none()
            && (tasks || s.activity.is_empty())
            && (!remote || s.machine_online()))
    {
        pill = pill
            .role("button")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .focus_ring(2.0, 3.0, p.k.c.border_focus)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                if s.mercury.recording != recording
                    || s.recording_shortcut()
                    || s.remote_machine() != remote
                {
                    return;
                }
                if recording.is_some() {
                    s.mercury.send(SessionCommand::StopListening);
                } else if !remote && (s.mercury.controls || tasks || !s.tasks.is_empty()) {
                    s.mercury.toggle_controls();
                } else if s.paused {
                    s.pause_voice(false);
                } else if s.voice_ready() && remote {
                    s.machine_speech();
                } else if s.voice_ready() {
                    // A companion click never targets an editor behind it.
                    s.mercury
                        .send(SessionCommand::StartListening { command: true });
                } else if s.activity.is_empty() {
                    s.navigate(Tab::Voice);
                }
            });
    }
    if !matrix && s.tab != Tab::Home {
        if let Some(r) = recording {
            let words = m
                .feedback
                .as_ref()
                .filter(|f| f.partial)
                .map(|f| f.body.as_str());
            let label = words.unwrap_or(if r.command { "Command" } else { "Listening…" });
            pill = pill.child(
                row()
                    .h_full()
                    .pl(height + 4.0)
                    .pr(20.0)
                    .center_y()
                    .justify_end()
                    .clip_fade_x_edges(18.0, 0.0)
                    .child(
                        text(label)
                            .nowrap()
                            .font(p.k.ty.ui_medium)
                            .color(p.k.c.text_base),
                    ),
            );
        }
    }
    let mut slot = col()
        .key("mercury")
        .w_full()
        .max_w(380.0)
        .h(height)
        .center()
        .child(pill);
    if matches!(s.tab, Tab::Home | Tab::Machines) && recording.is_some() && s.mic.mode.is_none() {
        return slot;
    }
    let panel = if remote && recording.is_none() {
        None
    } else if recording.is_none() && m.controls {
        Some(match &m.draft {
            Some((id, edit)) => follow_up(s, p, *id, edit),
            None => controls(s, p),
        })
    } else if let Some(r) = recording {
        let partial = m.feedback.as_ref().filter(|f| f.partial && matrix);
        let label = if let Some(words) = partial {
            words.body.as_str()
        } else if s.mic.mode.is_some() {
            "Microphone test"
        } else if r.command {
            "Command"
        } else {
            return slot;
        };
        Some(
            row().w_full().center().clip_fade_x_edges(16.0, 0.0).child(
                text(label)
                    .nowrap()
                    .font(p.k.ty.ui_medium)
                    .color(p.k.c.text_base),
            ),
        )
    } else if let Some(note) = m.feedback.as_ref().filter(|f| !f.partial) {
        Some(response(note, p))
    } else if tasks {
        Some(p.button(
            if s.tasks.iter().any(|t| t.approval.is_some()) {
                "Review approval"
            } else {
                "Show tasks"
            },
            |s| s.mercury.toggle_controls(),
        ))
    } else {
        None
    };
    if let Some(panel) = panel {
        if s.tab == Tab::Home {
            // Center the whole interaction. A drawer pinned above a centered
            // pill would extend past the title bar in a short window.
            return col()
                .w_full()
                .max_w(380.0)
                .gap(8.0)
                .child(panel)
                .child(slot);
        }
        slot = slot.child(
            col()
                .pin(Some(0.0), None, Some(0.0), Some(height + 8.0))
                .center()
                .child(panel),
        );
    }
    slot
}

#[cfg(target_os = "macos")]
fn response(note: &crate::pill::companion::Feedback, p: Paint) -> El {
    let revision = note.revision;
    let mut actions = row().center_y().gap(8.0);
    if note.usage {
        actions = actions.child(p.button("Manage usage", move |s| {
            if let Some(pill) = &s.mercury.floating {
                pill.update(move |s, _| s.manage_usage(revision));
            }
        }));
    }
    let copy = match note.copied {
        Some(true) => "Copied",
        Some(false) => "Retry copy",
        None => "Copy",
    };
    actions = actions
        .child(p.button(copy, move |s| {
            if let Some(note) = s
                .mercury
                .feedback
                .as_mut()
                .filter(|n| n.revision == revision)
            {
                note.copied = Some(haste_core::clipboard::copy_text(&note.body).is_ok());
            }
        }))
        .child(p.button("Dismiss", move |s| {
            if s.mercury
                .feedback
                .as_ref()
                .is_some_and(|n| n.revision == revision)
            {
                s.mercury.clear_feedback();
            }
        }));
    p.surface("mercury-feedback")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .border(p.hair, p.k.c.border_base)
        .child(
            col()
                .max_h(172.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    text(&note.body)
                        .w_full()
                        .wrap_anywhere()
                        .font(p.k.ty.ui)
                        .color(p.k.c.text_base),
                ),
        )
        .child(actions)
}

#[cfg(target_os = "macos")]
fn follow_up(s: &SettingsState, p: Paint, id: u64, edit: &TextEdit) -> El {
    let mut panel = p
        .surface("mercury-draft")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .border(p.hair, p.k.c.border_base);
    let cancel = p.button("Cancel", |s| s.mercury.draft = None);
    let Some(task) = s.tasks.iter().find(|t| t.id == id && t.can_follow_up) else {
        return panel
            .child(
                p.caption("The task changed. Nothing was sent.")
                    .role("status"),
            )
            .child(cancel);
    };
    let field = rune_kit::TextArea::new(edit)
        .label("Follow-up")
        .placeholder("Ask for a follow-up…")
        .width(None)
        .rows(3)
        .return_inserts_newline(true)
        .on_edit_opt(move |s: &mut SettingsState| {
            if !s.tasks.iter().any(|t| t.id == id && t.can_follow_up) {
                return None;
            }
            let (target, edit) = s.mercury.draft.as_mut()?;
            (*target == id).then_some(edit)
        })
        .build(p.k);
    panel = panel
        .child(
            col()
                .max_h(74.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    text(&format!("To: {}", task.title))
                        .font(p.k.ty.ui_medium)
                        .color(p.k.c.text_base)
                        .wrap_anywhere(),
                ),
        )
        .child(field);
    let mut actions = row().center_y().child(cancel).child(spacer());
    if edit.text.len() > 4096 {
        panel = panel.child(
            p.caption("Shorten the message to 4,096 bytes or fewer.")
                .role("status"),
        );
    } else if haste_core::session::is_cancel_phrase(&edit.text) {
        panel = panel.child(
            p.caption("To stop this task, cancel the draft and choose Stop.")
                .role("status"),
        );
    } else if !edit.text.trim().is_empty() {
        let reviewed = edit.text.clone();
        actions = actions.child(p.button("Send follow-up", move |s| {
            let m = &mut s.mercury;
            if !s.preview
                && m.controls
                && m.recording.is_none()
                && s.tasks.iter().any(|t| t.id == id && t.can_follow_up)
                && m.draft
                    .as_ref()
                    .is_some_and(|(target, edit)| *target == id && edit.text == reviewed)
            {
                let (_, mut edit) = m.draft.take().unwrap();
                m.send(SessionCommand::FollowUp {
                    id,
                    text: std::mem::take(&mut edit.text),
                });
                m.toggle_controls();
            }
        }));
    }
    panel.child(actions)
}

#[cfg(target_os = "macos")]
fn controls(s: &SettingsState, p: Paint) -> El {
    let mut content = col().w_full().gap(10.0);
    if s.tasks.is_empty() {
        content = content
            .child(p.value(s.voice_status()))
            .child(p.caption(&format!(
                "{} to dictate in a text field · {} for commands",
                shortcut_label(&s.settings.talk_hotkey),
                shortcut_label(&s.settings.command_hotkey),
            )))
            .child(
                row()
                    .gap(8.0)
                    .child(p.button("Microphone", |s| {
                        s.mercury.toggle_controls();
                        s.navigate(Tab::Voice);
                    }))
                    .child(p.button("Settings", |s| {
                        s.mercury.toggle_controls();
                        s.navigate(Tab::General);
                    })),
            )
            .child(
                row()
                    .gap(8.0)
                    .child(p.button(
                        if s.paused {
                            "Resume voice"
                        } else {
                            "Pause voice"
                        },
                        |s| {
                            s.pause_voice(!s.paused);
                        },
                    ))
                    .child(p.button(
                        if s.settings.pill.pinned {
                            "Auto-hide"
                        } else {
                            "Always show pill"
                        },
                        |s| {
                            s.settings.pill.pinned ^= true;
                            s.save();
                        },
                    )),
            );
    }
    for task in &s.tasks {
        let id = task.id;
        let paused = task.paused;
        let color = if task.selected {
            p.k.c.text_accent
        } else {
            p.k.c.text_base
        };
        let title = text(&task.title)
            .font(p.k.ty.ui_medium)
            .color(color)
            .wrap_anywhere()
            .label(&task.title)
            .role("button")
            .focusable(true)
            .focus_ring(1.5, 2.0, p.k.c.border_focus)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut SettingsState| s.mercury.send(SessionCommand::Select(id)));
        let mut item = col()
            .w_full()
            .gap(6.0)
            .key(&format!("task-{id}"))
            .child(title)
            .child(p.caption(&task.activity));
        if let Some(prompt) = &task.approval {
            item = item
                .child(
                    text(prompt)
                        .font(p.k.ty.ui)
                        .color(p.k.c.text_base)
                        .wrap_anywhere(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(p.button("Deny", move |s| {
                            s.mercury.send(SessionCommand::Decide(id, false))
                        }))
                        .child(p.button("Approve", move |s| {
                            s.mercury.send(SessionCommand::Decide(id, true))
                        })),
                );
        }
        if task.stopping {
            content = content.child(item.inert());
            continue;
        }
        let actions = if s.mercury.stopping == Some(id) {
            row()
                .key("confirm-stop")
                .gap(8.0)
                .child(p.button("Keep running", |s| s.mercury.stopping = None))
                .child(p.button("Stop task", move |s| {
                    if s.mercury.stopping == Some(id)
                        && s.tasks.iter().any(|t| t.id == id && !t.stopping)
                    {
                        s.mercury.send(SessionCommand::StopTask(id));
                        s.mercury.stopping = None;
                    }
                }))
        } else {
            let mut actions = row().key("task-actions").gap(8.0).child(p.button(
                if paused { "Resume" } else { "Pause" },
                move |s| {
                    s.mercury.send(SessionCommand::Pause(id, !paused));
                },
            ));
            if task.can_follow_up && !s.preview {
                actions = actions.child(p.button("Follow up", move |s| {
                    if s.tasks.iter().any(|t| t.id == id && t.can_follow_up) {
                        s.mercury.stopping = None;
                        s.mercury.draft = Some((id, TextEdit::new("")));
                    }
                }));
            }
            actions.child(p.button("Stop", move |s| s.mercury.stopping = Some(id)))
        };
        content = content.child(item.child(actions));
    }
    p.surface("mercury-controls")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .border(p.hair, p.k.c.border_base)
        .child(
            row()
                .center_y()
                .child(p.value(if s.tasks.is_empty() { "Voice" } else { "Tasks" }))
                .child(spacer())
                .child(p.button("Close", |s| s.mercury.toggle_controls())),
        )
        .child(
            col()
                .max_h(218.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(content),
        )
}

pub(super) fn discover(s: &SettingsState, p: Paint) -> El {
    let mut page = p.page("discover").child(p.caption(&format!(
        "Use {} for commands anywhere, or choose an example to run it now.",
        shortcut_label(&s.settings.command_hotkey)
    )));
    for (heading, examples) in [
        (
            "Ask Haste",
            ["What time is it?", "What does HTTP 429 mean?"],
        ),
        (
            "On this computer",
            ["What apps are running?", "How many displays are connected?"],
        ),
        ("Shortcuts", ["Open Haste Settings", "Open Haste History"]),
    ] {
        page = page.child(p.section(
            heading,
            p.group(
                heading,
                examples.into_iter().map(|phrase| {
                    row()
                        .key(phrase)
                        .role("button")
                        .label(phrase)
                        .focusable(true)
                        .focus_ring(1.5, -1.0, p.k.c.border_focus)
                        .center_y()
                        .px(18.0)
                        .h(58.0)
                        .gap(14.0)
                        .hover(p.k.c.hover)
                        .press(p.k.c.pressed)
                        .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                            s.mercury.send(SessionCommand::Example(phrase))
                        })
                        .child(icon(&SPEECH, 18.0).color(p.k.c.text_accent))
                        .child(p.value(phrase))
                        .child(spacer())
                        .child(icon(&NEXT, 14.0).color(p.k.c.icon_muted))
                }),
            ),
        ));
    }
    page
}

#[cfg(not(target_os = "macos"))]
pub(super) fn age_label(now: u64, timestamp: u64) -> String {
    let minutes = now.saturating_sub(timestamp) / 60_000;
    match minutes {
        0 => "Just now".into(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn escape_discards_only_voice_and_does_not_cancel_a_task() {
        let mut state = SettingsState::new(
            Default::default(),
            vec![],
            UiActions {
                dispatch: Arc::new(|_| unreachable!()),
            },
        );
        state.preview = false;
        let (commands, mut actions) = mpsc::unbounded_channel();
        let (keys, mut events) = mpsc::unbounded_channel();
        state.mercury.commands = Some(commands);
        state.mercury.escape = Some(keys.downgrade());
        state.mercury.recording = Some(Recording {
            locked: true,
            command: true,
        });
        assert!(dismiss(&mut state));
        assert!(matches!(
            events.try_recv(),
            Ok(haste_core::hotkey::HotkeyEvent::Cancel)
        ));
        assert!(actions.try_recv().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn home_starts_a_command_and_activity_keeps_one_themed_pill() {
        let (tx, mut commands) = mpsc::unbounded_channel();
        let mut state = SettingsState::new(
            Settings {
                first_run_complete: true,
                theme: Theme::Light,
                ..Default::default()
            },
            vec![],
            UiActions {
                dispatch: Arc::new(|_| unreachable!()),
            },
        );
        state.preview = false;
        state.speech_checking = false;
        state.speech_model.installed = true;
        state.snapshot_voice_ready();
        state.mercury.commands = Some(tx);
        let mut rt = rune::Runtime::with_text(
            state,
            view,
            WINDOW_MIN_SIZE,
            rune::Env::new(true, 1.0),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        assert_eq!(rt.state.tab, Tab::Home);
        assert!(rt.state.mercury.appearance.get().0);
        assert_eq!(rt.find_all_by_role("button", "Click to speak").len(), 1);
        rt.click("home-talk");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StartListening { command: true })
        ));
        rt.update(|s, _| {
            s.mercury.recording = Some(Recording {
                locked: true,
                command: true,
            })
        });
        rt.frame(0.0);
        rt.click("home-stop");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StopListening)
        ));
        rt.update(|s, _| {
            s.mercury.recording = None;
            s.settings.theme = Theme::Dark;
        });
        rt.frame(0.0);
        rt.click("Activity");
        assert_eq!(rt.state.tab, Tab::Activity);
        assert_eq!(rt.find_all_by_role("button", "Click to speak").len(), 1);
        rt.click("Home");
        assert!(!rt.state.mercury.appearance.get().0);
        assert_eq!(rt.find_all_by_role("button", "Click to speak").len(), 1);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn mercury_suspends_on_blur_and_does_not_replay_a_hidden_result() {
        let (send, _events) = std::sync::mpsc::channel();
        let mut spec = rune::AppSpec::without_init("Home", WINDOW_MIN_SIZE, view);
        spec.fonts = crate::pill::FONTS;
        spec.families = rune_theme_opencode::FAMILIES;
        spec.poll = Some(poll);
        let app = rune::App::new_with(spec, move || {
            SettingsState::new(
                Settings {
                    first_run_complete: true,
                    ..Default::default()
                },
                vec![],
                UiActions {
                    dispatch: Arc::new(move |action| send.send(action).unwrap()),
                },
            )
        })
        .on_focus(|s, focused, _| s.mercury.focused = focused);
        let mut rt = app.headless_runtime(WINDOW_MIN_SIZE, rune::Env::default());
        rt.window_focus(true);
        rt.frame(0.0);
        rt.frame(0.02);
        assert!(rt.state.mercury.visible());
        assert!(!rt.state.mercury.playback.animating());
        assert!(rt.next_wake().is_some_and(|d| d.as_secs() >= 7));
        rt.update(|s, _| s.mercury.pose = crate::hare::Pose::Working);
        rt.frame(0.0);
        rt.frame(0.2);
        let running = rt.state.mercury.playback.frame();
        assert!((72.0..96.0).contains(&running[0]));
        rt.window_focus(false);
        rt.frame(0.0);
        assert!(!rt.state.mercury.playback.animating());
        rt.frame(20.0);
        rt.window_focus(true);
        rt.frame(0.0);
        assert_eq!(rt.state.mercury.playback.frame(), running);
        rt.update(|s, _| s.navigate(Tab::General));
        rt.frame(0.0);
        rt.frame(0.02);
        assert_eq!(
            rt.state.mercury.playback.animating(),
            cfg!(target_os = "macos")
        );
        rt.window_focus(false);
        rt.update(|s, _| s.mercury.pose = crate::hare::Pose::Success);
        rt.frame(0.0);
        rt.window_focus(true);
        rt.update(|s, _| s.navigate(Tab::Home));
        rt.frame(0.0);
        rt.frame(0.1);
        assert_eq!(rt.state.mercury.playback.frame(), [0.0; 4]);
        assert!(!rt.state.mercury.playback.animating());
    }
}
