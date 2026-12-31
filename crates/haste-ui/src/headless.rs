//! Headless GPU PNG renderer for Haste's UI surfaces (pill states, gliding
//! agent cursor, Settings pages, and first-run onboarding).
//!
//! Uses Rune's real `Gpu` + `Offscreen` + `Renderer` plus Haste's real WGSL
//! `HoloPainter` and `CursorPainter` so snapshots match desktop output pixel
//! for pixel.

use crate::cursor::{CursorPainter, CursorUniforms};
use crate::holo_painter::HoloPainter;
use crate::pill::{pill_view, Permission, PillCallbacks, PillOverlayState, HOLO_EFFECT_MARK};
use crate::preview::example_level;
use crate::settings::{view as settings_view, SettingsState, Tab, UiActions, WINDOW_SIZE};
use haste_core::auth::chatgpt::{ChatGptSession, MANAGE_USAGE_URL, PLAN_SCOPE};
use haste_core::error::{Error, Result};
use haste_core::overlay::{PillState, TaskView};
use haste_core::storage::{DevArtifacts, HistoryEntry, ListeningStyle, Settings, Theme};
use haste_core::trace::{
    Activation, Input, Intent, Mode, Route, Source, Status, Timings, Trace, Verification,
};
use haste_core::voice::MicrophoneMode;
use rune::render::{write_png, Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};
use rune::text::TextSystem;
use rune::{Env, Runtime};
use std::path::{Path, PathBuf};

fn format() -> rune::wgpu::TextureFormat {
    OFFSCREEN_FORMAT.remove_srgb_suffix()
}

fn new_text_system() -> TextSystem {
    TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES)
}
fn render_pill_png(
    gpu: &Gpu,
    renderer: &mut Renderer,
    holo: &HoloPainter,
    path: &Path,
    mut state: PillOverlayState,
    env: Env,
) -> Result<()> {
    state.settle_geometry();
    if matches!(
        state.state,
        PillState::Listening { .. } | PillState::Thinking
    ) {
        // Same elapsed time for every level, using the live response curve.
        state.advance(1.65, false);
    }
    let initial = state.surface_size();
    let mut rt = Runtime::with_text(state, pill_view, initial, env, new_text_system());
    rt.set_srgb_blend(true);
    rt.settle_all();
    rt.frame(0.0);
    // Rune delivers the wrapped text layout to the observer on the next turn.
    if initial.1 > crate::pill::PILL_SURFACE.1 {
        rt.frame(1.0 / 60.0);
    }
    let size = rt.state.surface_size();
    if size != initial {
        rt.set_viewport(size, env.scale);
        rt.settle_all();
        rt.frame(0.0);
    }
    let scale = env.scale;
    let (w, h) = (
        (size.0 * scale).round() as u32,
        (size.1 * scale).round() as u32,
    );
    let target = Offscreen::with_format(&gpu.device, w, h, format());

    let clear = if env.system_dark {
        [0.055, 0.062, 0.090, 1.0]
    } else {
        [0.94, 0.95, 0.97, 1.0]
    };
    let mut uniforms = rt.state.uniforms(size, scale);
    // Freeze the same instant across scales and microphone levels.
    uniforms.hare = rt.state.hare_pose().sample(0.55, rt.state.reduce_motion);
    renderer.upload_images(&gpu.device, &gpu.queue, &mut rt.images);
    renderer.prepare(
        &gpu.device,
        &gpu.queue,
        &mut rt.text.atlas,
        &rt.instances,
        (w, h),
    );

    holo.write_uniforms(&gpu.queue, &uniforms);
    let pixels = draw_pill(gpu, renderer, holo, &target, clear);
    write_png(path, w, h, &pixels).map_err(|e| Error::new(format!("write {}: {e}", path.display())))
}

fn draw_pill(
    gpu: &Gpu,
    renderer: &Renderer,
    holo: &HoloPainter,
    target: &Offscreen,
    clear: [f32; 4],
) -> Vec<u8> {
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.draw_with(&mut encoder, &target.view, clear, &mut |pass, site| {
        if site.mark == HOLO_EFFECT_MARK {
            holo.draw_in_pass(pass);
        }
    });
    target.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    target.read(&gpu.device)
}

fn render_cursor_png(gpu: &Gpu, painter: &CursorPainter, path: &Path, elapsed: f32) -> Result<()> {
    let (w, h) = (640u32, 320u32);
    let target = Offscreen::with_format(&gpu.device, w, h, format());
    let scale = 2.0;
    let uniforms = CursorUniforms::snapshot((w as f32 / scale, h as f32 / scale), scale, elapsed);

    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    painter.draw(&gpu.queue, &mut encoder, &target.view, &uniforms);
    target.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let mut pixels = target.read(&gpu.device);
    // Composite premultiplied cursor over a subtle obsidian desktop tint.
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3] as f32 / 255.0;
        let inv = 1.0 - a;
        px[0] = (px[0] as f32 + 14.0 * inv).min(255.0) as u8;
        px[1] = (px[1] as f32 + 16.0 * inv).min(255.0) as u8;
        px[2] = (px[2] as f32 + 23.0 * inv).min(255.0) as u8;
        px[3] = 255;
    }
    write_png(path, w, h, &pixels).map_err(|e| Error::new(format!("write {}: {e}", path.display())))
}

fn render_settings_png(
    holo: &HoloPainter,
    gpu: &Gpu,
    renderer: &mut Renderer,
    path: &Path,
    state: SettingsState,
) -> Result<()> {
    render_view(
        gpu,
        renderer,
        path,
        state,
        settings_view,
        WINDOW_SIZE,
        Env::default(),
        |s, size| {
            (cfg!(target_os = "macos") && s.settings.first_run_complete)
                .then(|| (holo, s.mercury.uniforms(size, Env::default().scale, false)))
        },
    )
}

fn render_view<'a, S: 'static>(
    gpu: &Gpu,
    renderer: &mut Renderer,
    path: &Path,
    state: S,
    view: fn(&S, &mut rune::Cx<S>) -> rune::El,
    size: (f32, f32),
    env: Env,
    effect: impl FnOnce(&S, (u32, u32)) -> Option<(&'a HoloPainter, crate::holo_painter::HoloUniforms)>,
) -> Result<()> {
    let (w, h) = (
        (size.0 * env.scale).round() as u32,
        (size.1 * env.scale).round() as u32,
    );
    let target = Offscreen::with_format(&gpu.device, w, h, format());
    let mut rt = Runtime::with_text(state, view, size, env, new_text_system());
    #[cfg(target_os = "macos")]
    rt.set_titlebar_inset(rune::Chrome::DEFAULT.titlebar_inset());
    rt.set_srgb_blend(true);
    rt.settle_all();
    rt.frame(0.0);

    // The companion's embedded Mercury uses the same compositing pass as live.
    let pixels = if let Some((painter, uniforms)) = effect(&rt.state, (w, h)) {
        // Draw at the effect marker in the same pass as text and controls.
        renderer.upload_images(&gpu.device, &gpu.queue, &mut rt.images);
        renderer.set_fade_stops(rt.fade_stops());
        renderer.prepare(
            &gpu.device,
            &gpu.queue,
            &mut rt.text.atlas,
            &rt.instances,
            (w, h),
        );
        painter.write_uniforms(&gpu.queue, &uniforms);
        draw_pill(gpu, renderer, painter, &target, rt.clear_color())
    } else {
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
        target.read(&gpu.device)
    };
    write_png(path, w, h, &pixels).map_err(|e| Error::new(format!("write {}: {e}", path.display())))
}

fn sample_history() -> Vec<HistoryEntry> {
    vec![
        HistoryEntry {
            id: "run-1".into(),
            timestamp_unix_ms: 1_797_395_534_000,
            transcript: "Reproduce the checkout bug in Chrome and grab the console errors".into(),
            target_window: "Checkout — Localhost:3000 — chrome.exe (pid 18420)".into(),
            model: "gpt-6.1-sol".into(),
            status: "done".into(),
            summary: "Captured 2 console errors and a 500 POST /api/checkout".into(),
            duration_ms: 6800,
            first_action_ms: Some(580),
            steps: vec![
                "cdp_navigate".into(),
                "cdp_click".into(),
                "cdp_logs".into(),
                "cdp_screenshot".into(),
            ],
            artifacts: DevArtifacts {
                console_errors: vec![
                    "[console.error] TypeError: Cannot read properties of undefined (reading 'priceId')".into(),
                    "[exception] Uncaught CheckoutError: stripe session missing".into(),
                ],
                network_logs: vec!["HTTP 500 http://localhost:3000/api/checkout".into()],
                screenshots: vec![PathBuf::from("screenshots/cdp-checkout.png")],
                repro_steps: vec![
                    "Navigate to http://localhost:3000/checkout".into(),
                    "Click button[data-testid='pay-test']".into(),
                ],
                report: Default::default(),
            },
        },
        HistoryEntry {
            id: "run-2".into(),
            timestamp_unix_ms: 1_797_392_100_000,
            transcript: "Set up a GitHub OAuth app pointing to localhost 3000".into(),
            target_window: "New OAuth App — GitHub — chrome.exe (pid 18420)".into(),
            model: "gpt-6.1-sol".into(),
            status: "done".into(),
            summary: "Filled callback URL and paused for submit approval".into(),
            duration_ms: 11200,
            first_action_ms: Some(610),
            steps: vec!["cdp_snapshot".into(), "cdp_type".into()],
            artifacts: DevArtifacts::default(),
        },
    ]
}

fn sample_dictation_receipt(state: &mut SettingsState) {
    let entry = &state.dictated[0];
    state.traces = Some(Ok(vec![Trace {
        id: entry.id.clone(),
        at_ms: entry.timestamp_unix_ms,
        source: Source::Shortcut,
        origin: Some(Source::Shortcut.origin(Activation::Hold, Input::Voice)),
        destination: Some(haste_core::trace::Destination::local()),
        mode: Mode::Dictate,
        route: Route::Dictation,
        status: Status::Completed,
        intents: vec![Intent::Insert],
        verification: Verification::Inserted,
        provider_cost: Some(0.0),
        warm: Some(true),
        timing: Timings {
            mic_ready_ms: Some(47.2),
            first_partial_ms: Some(731.5),
            released_ms: Some(entry.duration_ms as f64),
            final_text_ms: Some(entry.duration_ms as f64 + 83.0),
            inserted_ms: Some(entry.duration_ms as f64 + 90.5),
            total_ms: entry.duration_ms as f64 + 91.0,
            ..Default::default()
        },
        ..Default::default()
    }]));
}

fn demo_settings_state(tab: Tab, first_run: bool) -> SettingsState {
    let settings = Settings {
        first_run_complete: !first_run,
        ..Default::default()
    };
    let mut st = SettingsState::new(
        settings,
        sample_history(),
        UiActions {
            dispatch: std::sync::Arc::new(|_| unreachable!("snapshots are read-only")),
        },
    );
    st.tab = tab;
    st.traces = Some(Ok(Vec::new()));
    st.preview = false;
    st.speech_checking = false;
    st.snapshot_connections();
    #[cfg(windows)]
    if tab == Tab::Devices {
        st.set_remote(haste_core::remote::Status {
            enabled: true,
            device: Some(haste_core::remote::Device {
                name: "iPhone".into(),
                model: "iPhone Duo".into(),
                connected: true,
                last_seen: 1_800_000_000,
                uptime: true,
                activity: true,
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    #[cfg(target_os = "macos")]
    if matches!(tab, Tab::Devices | Tab::Machines) {
        st.set_remote(haste_core::remote::Status {
            enabled: true,
            device: Some(haste_core::remote::Device {
                name: "iPhone".into(),
                model: "iPhone Duo".into(),
                connected: true,
                last_seen: 1_800_000_000,
                expanded: true,
                intelligence: false,
                apps: true,
                dictation: false,
                profile: false,
                activity: true,
                agent_answers: false,
                direct: false,
                review_plans: false,
                file_names: false,
            }),
            ..Default::default()
        });
    }
    if tab == Tab::Profile {
        st.snapshot_profile(
            vec![
                (
                    "Display 1".into(),
                    "3440 × 1440 at 100% · origin -3440, 0 · 2 windows".into(),
                ),
                (
                    "Display 2 (primary)".into(),
                    "3840 × 2160 at 150% · origin 0, 0 · 4 windows".into(),
                ),
            ],
            haste_core::storage::events::Profile {
                tasks: st.history.len() as u64,
                successes: st
                    .history
                    .iter()
                    .filter(|entry| entry.status == "done")
                    .count() as u64,
                actions: st
                    .history
                    .iter()
                    .map(|entry| entry.steps.len() as u64)
                    .sum(),
                ..Default::default()
            },
        );
    }
    if !first_run {
        st.chatgpt = Some(ChatGptSession {
            host_id: "urn:uuid:demo".into(),
            client_id: Some("oaiapp_demo".into()),
            access_token: Some("tok".into()),
            refresh_token: Some("ref".into()),
            id_token: None,
            scopes: vec![PLAN_SCOPE.into()],
            expires_at_unix_secs: u64::MAX,
            email: Some("jack@haste.dev".into()),
            name: Some("Jack".into()),
        });
    }
    st
}

/// Render every Haste UI surface into PNGs under `out_dir` and return the
/// written file paths.
pub fn render_all_snapshots(out_dir: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| Error::new(format!("create {}: {e}", out_dir.display())))?;

    let gpu = Gpu::headless();
    let mut renderer = Renderer::new(&gpu.device, format());
    renderer.set_srgb_blend(true);
    let holo = HoloPainter::new(&gpu.device, format());

    let mut written = Vec::new();

    // 1. Pill states
    let mut verified = DevArtifacts::default();
    verified
        .report
        .attempts
        .push(haste_core::storage::events::Attempt {
            action: "clipboard_write".into(),
            strategy: "native".into(),
            requested: 1,
            completed: 1,
            code: "ok".into(),
            ..Default::default()
        });
    let pill_cases = [
        ("pill-idle.png", PillState::Idle, true, 0.0),
        ("pill-thinking.png", PillState::Thinking, false, 1.4),
        (
            "pill-success.png",
            PillState::Done {
                summary: "Copied".into(),
                artifacts: verified,
            },
            false,
            0.0,
        ),
        ("pill-cancelled.png", PillState::Cancelled, false, 0.0),
        (
            "pill-stuck.png",
            PillState::Stuck {
                note: "Sign in to continue".into(),
            },
            false,
            0.0,
        ),
        (
            "pill-error.png",
            PillState::Error {
                message: "Could not reach the browser".into(),
            },
            false,
            0.0,
        ),
        (
            "pill-working.png",
            PillState::ToolRunning {
                tool: "compi".into(),
                activity: "12 tests passed · Checking folders".into(),
            },
            true,
            1.8,
        ),
        (
            "pill-plan.png",
            PillState::NeedsApproval {
                action: "Plan: Save each pane’s size and folder, reopen the layout, then test it locally. No push.".into(),
            },
            true,
            0.0,
        ),
        (
            "pill-finished.png",
            PillState::Done {
                summary: "Split panes restored\n3 files changed · 42 tests passed".into(),
                artifacts: DevArtifacts::default(),
            },
            true,
            0.0,
        ),
        (
            "pill-app-result.png",
            PillState::Done {
                summary: "4 duplicate tabs closed\nThe active tab stayed open.".into(),
                artifacts: DevArtifacts::default(),
            },
            false,
            0.0,
        ),
        (
            "pill-approval.png",
            PillState::NeedsApproval {
                action: "Create the OAuth app on GitHub?".into(),
            },
            true,
            1.1,
        ),
        (
            "pill-done.png",
            PillState::Done {
                summary: "Copied 2 console errors + 500 POST /api/checkout".into(),
                artifacts: DevArtifacts {
                    console_errors: vec!["TypeError".into()],
                    ..Default::default()
                },
            },
            false,
            0.5,
        ),
        (
            "pill-limit.png",
            PillState::Limit {
                reason: "ChatGPT plan usage limit reached".into(),
                manage_usage_url: Some(MANAGE_USAGE_URL.into()),
            },
            true,
            0.8,
        ),
    ];

    let desktop = Env::new(true, 1.0);
    for (file, pill_state, pinned, phase) in pill_cases {
        // Exercise a light app on a dark desktop, not just System on a light desktop.
        for (theme, state, path) in [
            (
                Theme::Light,
                pill_state.clone(),
                out_dir.join(file.replace(".png", "-pearl.png")),
            ),
            (Theme::System, pill_state, out_dir.join(file)),
        ] {
            let mut st = PillOverlayState::new(
                pinned,
                PillCallbacks {
                    preview: true,
                    ..Default::default()
                },
            );
            st.theme = theme;
            st.set_tasks(crate::preview::example_tasks(&state));
            st.set_pill_state(state);
            st.phase = phase;
            render_pill_png(&gpu, &mut renderer, &holo, &path, st, desktop)?;
            written.push(path);
        }
    }

    let question = PillState::NeedsApproval {
        action: "Which folder should reopen in each pane?".into(),
    };
    let mut tasks = crate::preview::example_tasks(&question);
    tasks[0].choices = vec!["Project folder".into(), "Last working folder".into()];
    tasks[0].activity = "Needs an answer".into();
    let mut st = PillOverlayState::new(false, PillCallbacks::default());
    st.set_tasks(tasks);
    st.set_pill_state(question);
    let path = out_dir.join("pill-question.png");
    render_pill_png(&gpu, &mut renderer, &holo, &path, st, desktop)?;
    written.push(path);

    for (file, command, partial) in [
        ("pill-talk.png", false, ""),
        ("pill-dictation.png", false, "I’ll be back in five minutes."),
        ("pill-command.png", true, ""),
    ] {
        let mut st = PillOverlayState::new(true, PillCallbacks::default());
        st.set_pill_state(PillState::Listening {
            locked: false,
            command,
            partial: partial.into(),
        });
        st.voice_level = example_level(0.72);
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, desktop)?;
        written.push(path);
    }

    for (file, permission) in [
        ("pill-accessibility.png", Permission::Accessibility),
        ("pill-microphone.png", Permission::Microphone),
    ] {
        let mut st = PillOverlayState::new(false, PillCallbacks::default());
        st.set_permission(Some(permission));
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, desktop)?;
        written.push(path);
    }

    for (file, scale, dark, hover, menu) in [
        ("pill-idle-125.png", 1.25, true, false, false),
        ("pill-idle-150.png", 1.5, false, false, false),
        ("pill-hover.png", 1.5, true, true, false),
        ("pill-menu.png", 1.0, true, false, true),
        ("pill-menu-150.png", 1.5, false, false, true),
    ] {
        let mut st = PillOverlayState::new(true, PillCallbacks::default());
        if hover {
            st.hover_at(72.0);
        }
        if menu {
            st.expand(true);
        }
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, Env::new(dark, scale))?;
        written.push(path);
    }

    for (file, state, expanded) in [
        ("pill-reply.png", crate::preview::example_reply(), false),
        ("pill-answer.png", crate::preview::example_answer(), false),
        (
            "pill-answer-expanded.png",
            crate::preview::example_answer(),
            true,
        ),
        ("pill-discover.png", PillState::Discover, true),
        (
            "pill-error-details.png",
            PillState::Error {
                message: "Could not reach Chrome.\nCheck browser access in Haste Settings.".into(),
            },
            true,
        ),
    ] {
        let mut st = PillOverlayState::new(false, PillCallbacks::default());
        st.set_pill_state(state);
        st.expand(expanded);
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, desktop)?;
        written.push(path);
    }

    for (file, scale, dark) in [
        ("pill-discover-125.png", 1.25, true),
        ("pill-discover-150.png", 1.5, false),
    ] {
        let mut st = PillOverlayState::new(false, PillCallbacks::default());
        st.set_pill_state(PillState::Discover);
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, Env::new(dark, scale))?;
        written.push(path);
    }

    use ListeningStyle::{Both, Matrix, Transcript};
    for (file, style, level, reduced, locked, env) in [
        (
            "pill-listening-silence.png",
            Matrix,
            0.0,
            false,
            false,
            desktop,
        ),
        (
            "pill-listening-quiet.png",
            Matrix,
            0.12,
            false,
            false,
            desktop,
        ),
        ("pill-listening.png", Matrix, 0.48, false, false, desktop),
        (
            "pill-listening-light.png",
            Matrix,
            0.48,
            false,
            false,
            Env::new(false, 1.0),
        ),
        (
            "pill-listening-125.png",
            Matrix,
            0.48,
            false,
            false,
            Env::new(true, 1.25),
        ),
        (
            "pill-listening-light-125.png",
            Matrix,
            0.48,
            false,
            false,
            Env::new(false, 1.25),
        ),
        (
            "pill-listening-dark-150.png",
            Matrix,
            0.48,
            false,
            false,
            Env::new(true, 1.5),
        ),
        (
            "pill-listening-150.png",
            Matrix,
            0.48,
            false,
            false,
            Env::new(false, 1.5),
        ),
        (
            "pill-listening-loud.png",
            Matrix,
            1.0,
            false,
            false,
            desktop,
        ),
        (
            "pill-listening-reduced.png",
            Matrix,
            0.48,
            true,
            false,
            desktop,
        ),
        ("pill-listening-both.png", Both, 0.48, false, false, desktop),
        (
            "pill-listening-transcript.png",
            Transcript,
            0.48,
            false,
            false,
            desktop,
        ),
        ("pill-locked.png", Matrix, 0.48, false, true, desktop),
    ] {
        let mut st = PillOverlayState::new(false, PillCallbacks::default());
        st.listening = style;
        st.reduce_motion = reduced;
        st.set_pill_state(PillState::Listening {
            locked,
            command: false,
            partial: "Reproduce the checkout bug in Chrome and grab console errors".into(),
        });
        st.voice_level = example_level(level);
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, env)?;
        written.push(path);
    }

    for (file, expanded, speaking) in [
        ("pill-tasks.png", true, false),
        ("pill-dictating-tasks.png", false, true),
        ("pill-dictating-expanded.png", true, true),
    ] {
        let mut st = PillOverlayState::new(false, PillCallbacks::default());
        st.set_tasks(vec![
            TaskView {
                choices: vec![],
                #[cfg(any(windows, target_os = "macos"))]
                can_follow_up: false,
                #[cfg(any(windows, target_os = "macos"))]
                stopping: false,
                id: 1,
                title: "Check the checkout page".into(),
                activity: "Reading console errors".into(),
                approval: None,
                paused: false,
                selected: true,
            },
            TaskView {
                choices: vec![],
                #[cfg(any(windows, target_os = "macos"))]
                can_follow_up: false,
                #[cfg(any(windows, target_os = "macos"))]
                stopping: false,
                id: 2,
                title: "Register the GitHub app".into(),
                activity: "Waiting for approval".into(),
                approval: Some(
                    "Create the GitHub OAuth app with the callback http://localhost:3000?".into(),
                ),
                paused: false,
                selected: false,
            },
            TaskView {
                choices: vec![],
                #[cfg(any(windows, target_os = "macos"))]
                can_follow_up: false,
                #[cfg(any(windows, target_os = "macos"))]
                stopping: false,
                id: 3,
                title: "Review the last deployment".into(),
                activity: "Checking build logs".into(),
                approval: None,
                paused: true,
                selected: false,
            },
        ]);
        if speaking {
            st.set_pill_state(PillState::Listening {
                locked: false,
                command: false,
                partial: "The fix is ready to review. Please check the payment flow on mobile."
                    .into(),
            });
            st.voice_level = example_level(0.76);
        } else {
            st.set_pill_state(PillState::ToolRunning {
                tool: "cdp_logs".into(),
                activity: "Reading console errors".into(),
            });
        }
        st.expand(expanded);
        st.phase = 1.8;
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st, desktop)?;
        written.push(path);
    }

    // 2. A single pointer in flight, clicking, and at rest.
    let cursor = CursorPainter::new(&gpu.device, format());
    for (name, elapsed) in [
        ("cursor-glide.png", 0.074),
        ("cursor-click.png", 0.160),
        ("cursor-pointer.png", 0.415),
    ] {
        let path = out_dir.join(name);
        render_cursor_png(&gpu, &cursor, &path, elapsed)?;
        written.push(path);
    }

    use crate::tray::panel;
    for (name, dark, scale, picking) in [
        ("tray-dark.png", true, 2.0, false),
        ("tray-light.png", false, 1.25, false),
        ("tray-microphones.png", true, 1.5, true),
    ] {
        let path = out_dir.join(name);
        render_view(
            &gpu,
            &mut renderer,
            &path,
            panel::Panel::snapshot(picking),
            panel::view,
            panel::SIZE,
            Env::new(dark, scale),
            |_, _| None,
        )?;
        written.push(path);
    }
    for (name, dark, size) in [
        ("home.png", true, WINDOW_SIZE),
        ("home-light.png", false, WINDOW_SIZE),
        ("home-command.png", true, crate::settings::WINDOW_MIN_SIZE),
        (
            "home-command-light.png",
            false,
            crate::settings::WINDOW_MIN_SIZE,
        ),
        ("home-idle.png", true, crate::settings::WINDOW_MIN_SIZE),
        (
            "home-light-small.png",
            false,
            crate::settings::WINDOW_MIN_SIZE,
        ),
    ] {
        let path = out_dir.join(name);
        let mut home = demo_settings_state(Tab::Home, false);
        home.speech_model.installed = true;
        #[cfg(target_os = "macos")]
        home.snapshot_voice_ready();
        if name.starts_with("home-command") {
            home.mercury.recording = Some(crate::settings::home::Recording {
                locked: true,
                command: true,
            });
            home.mercury.level = example_level(0.72);
            home.mercury.pose = crate::hare::Pose::Command;
            home.activity = "Recording a command";
        }
        render_view(
            &gpu,
            &mut renderer,
            &path,
            home,
            settings_view,
            size,
            Env::new(dark, 1.0),
            |s, size| {
                let mut uniforms = s.mercury.uniforms(size, 1.0, false);
                uniforms.hare = s.mercury.pose.sample(0.55, false);
                Some((&holo, uniforms))
            },
        )?;
        written.push(path);
    }

    #[cfg(any(windows, target_os = "macos"))]
    for (theme, dark) in [("obsidian", true), ("pearl", false)] {
        for (case, tab, selection) in [
            ("decision", Tab::Home, "haste:plan"),
            ("type", Tab::Home, ""),
            ("dictation", Tab::Home, "split"),
            ("running", Tab::Home, "omp:reconnect"),
            ("result", Tab::Home, "haste:pause"),
            ("question", Tab::Home, "haste:choice"),
            ("choice", Tab::Activity, "haste:choice"),
            ("inbox", Tab::Activity, ""),
            ("plan", Tab::Activity, "haste:plan"),
            ("approval", Tab::Activity, "haste:tabs"),
            ("expired", Tab::Activity, "haste:expired"),
            ("action", Tab::Activity, "haste:pause"),
            ("dictation", Tab::History, ""),
            ("editing", Tab::Activity, "omp:reconnect"),
            ("workers", Tab::Activity, "tests"),
            ("task-files", Tab::Activity, "tests"),
            ("decision", Tab::Activity, "split"),
            ("follow-up", Tab::Activity, "review"),
            ("single", Tab::Activity, "search"),
            ("machines", Tab::Machines, ""),
            ("apps", Tab::Machines, ""),
            ("files", Tab::Machines, ""),
            ("windows", Tab::Machines, ""),
            ("windows-agents", Tab::Machines, ""),
            ("windows-terminal", Tab::Machines, ""),
            ("windows-offline", Tab::Machines, ""),
            ("ubuntu", Tab::Machines, ""),
            ("ubuntu-terminals", Tab::Machines, ""),
            ("ubuntu-system", Tab::Machines, ""),
            ("ubuntu-pane", Tab::Machines, ""),
            ("ubuntu-voice", Tab::Machines, ""),
            ("terminals", Tab::Machines, ""),
            ("agents", Tab::Machines, ""),
            ("idle", Tab::Machines, "idle"),
            ("command", Tab::Activity, "split"),
        ] {
            for (suffix, size) in [
                ("", WINDOW_SIZE),
                ("-small", crate::settings::WINDOW_MIN_SIZE),
            ] {
                let page = if tab == Tab::Home { "home" } else { "activity" };
                let path = out_dir.join(format!("{page}-{case}-{theme}{suffix}.png"));
                let mut state = demo_settings_state(tab, false);
                state.speech_model.installed = true;
                #[cfg(target_os = "macos")]
                if tab == Tab::Home {
                    state.snapshot_voice_ready();
                }
                state.workspace.sample(tab == Tab::Machines, selection);
                #[cfg(target_os = "macos")]
                if tab == Tab::Home {
                    state.mercury.project = Some("Compi".into());
                    if case == "type" {
                        state.mercury.task = Some(rune::TextEdit::new(
                            "Restore split panes in Compi and check that the folders reopen.",
                        ));
                    }
                }
                if tab == Tab::Machines {
                    state.settings.machine_hosts.insert("desktop".into(), true);
                    state.settings.machine_hosts.insert("server".into(), false);
                    state.workspace.sample_inventory(case);
                }
                state.history.insert(
                    0,
                    HistoryEntry {
                        id: "paused".into(),
                        timestamp_unix_ms: haste_core::storage::now_unix_ms(),
                        transcript: "Pause playback".into(),
                        target_window: String::new(),
                        model: String::new(),
                        status: "done".into(),
                        summary: "Spotify is paused.".into(),
                        duration_ms: 350,
                        first_action_ms: Some(120),
                        steps: vec!["Send playback or speaker command".into()],
                        artifacts: Default::default(),
                    },
                );
                if tab == Tab::Activity && selection == "review" {
                    state.collapsed = true;
                }
                #[cfg(target_os = "macos")]
                if tab == Tab::Home && !selection.is_empty() {
                    state.workspace.focus_home(Some(selection.into()), 1);
                } else if !selection.is_empty() {
                    state.workspace.select(Some(selection.into()));
                }
                #[cfg(windows)]
                if tab != Tab::Home && !selection.is_empty() {
                    state.workspace.select(Some(selection.into()));
                }
                #[cfg(target_os = "macos")]
                if tab == Tab::History {
                    crate::activity::Workspace::sample_history(&mut state, !suffix.is_empty());
                    sample_dictation_receipt(&mut state);
                } else if case == "dictation" {
                    state.mercury.recording = Some(crate::settings::home::Recording {
                        locked: false,
                        command: false,
                    });
                    state.mercury.level = example_level(0.56);
                    state.mercury.pose = crate::hare::Pose::Listening;
                    state.mercury.feedback = Some(crate::pill::companion::Feedback {
                        revision: 1,
                        body:
                            "Let’s review the shortcut changes after the regression tests finish."
                                .into(),
                        partial: true,
                        completion: false,
                        deadline: None,
                        usage: false,
                        copied: None,
                    });
                    state.activity = "Recording";
                } else if case == "task-files" {
                    state.workspace.toggle_files();
                } else if tab == Tab::Activity && case == "decision" {
                    state.workspace.choose_answer(1);
                } else if matches!(case, "command" | "ubuntu-voice") {
                    state.mercury.recording = Some(crate::settings::home::Recording {
                        locked: true,
                        command: true,
                    });
                    state.mercury.level = example_level(0.72);
                    state.mercury.pose = crate::hare::Pose::Command;
                    state.activity = "Recording a command";
                }
                #[cfg(windows)]
                if case == "task-files" {
                    state.workspace.toggle_files();
                } else if tab == Tab::Activity && case == "decision" {
                    state.workspace.choose_answer(1);
                } else if matches!(case, "command" | "ubuntu-voice") {
                    state.mercury.recording = Some(crate::settings::home::Recording {
                        locked: true,
                        command: true,
                    });
                    state.mercury.level = example_level(0.72);
                    state.mercury.pose = crate::hare::Pose::Command;
                    state.activity = "Recording a command";
                }
                state.settings.pill.reduce_motion = !suffix.is_empty();
                render_view(
                    &gpu,
                    &mut renderer,
                    &path,
                    state,
                    settings_view,
                    size,
                    Env::new(dark, 1.0),
                    |s, size| {
                        let reduced = s.settings.pill.reduce_motion;
                        let mut uniforms = s.mercury.uniforms(size, 1.0, reduced);
                        uniforms.hare = s.mercury.pose.with_tasks(&s.tasks).sample(0.55, reduced);
                        Some((&holo, uniforms))
                    },
                )?;
                written.push(path);
            }
        }
    }

    // 3. Settings tabs + First-Run onboarding
    let window_cases = [
        ("discover.png", Tab::Discover, false),
        ("settings-general.png", Tab::General, false),
        ("settings-voice.png", Tab::Voice, false),
        ("settings-sound.png", Tab::Sound, false),
        ("settings-intelligence.png", Tab::Intelligence, false),
        #[cfg(not(target_os = "macos"))]
        ("settings-connections.png", Tab::Connections, false),
        ("settings-browser.png", Tab::Browser, false),
        #[cfg(any(target_os = "macos", windows))]
        ("settings-devices.png", Tab::Devices, false),
        #[cfg(target_os = "macos")]
        ("settings-media.png", Tab::Media, false),
        ("settings-advanced.png", Tab::Advanced, false),
        ("settings-projects.png", Tab::Projects, false),
        ("settings-skills.png", Tab::Skills, false),
        ("settings-profile.png", Tab::Profile, false),
        ("settings-appearance.png", Tab::Appearance, false),
        ("settings-privacy.png", Tab::Privacy, false),
        ("settings-history.png", Tab::History, false),
        ("onboarding.png", Tab::General, true),
    ];
    for (file, tab, first_run) in window_cases {
        let path = out_dir.join(file);
        render_settings_png(
            &holo,
            &gpu,
            &mut renderer,
            &path,
            demo_settings_state(tab, first_run),
        )?;
        written.push(path);
    }

    #[cfg(target_os = "macos")]
    {
        let path = out_dir.join("settings-browser-setup.png");
        let mut state = demo_settings_state(Tab::Browser, false);
        state.settings.browser_access = false;
        render_settings_png(&holo, &gpu, &mut renderer, &path, state)?;
        written.push(path);
    }

    #[cfg(any(target_os = "macos", windows))]
    {
        let path = out_dir.join("settings-iphone-setup.png");
        let mut state = demo_settings_state(Tab::Devices, false);
        state.set_remote(Default::default());
        render_settings_png(&holo, &gpu, &mut renderer, &path, state)?;
        written.push(path);
    }

    let path = out_dir.join("settings-history-receipt.png");
    let mut state = demo_settings_state(Tab::History, false);
    let entry = &mut state.history[0];
    entry.transcript = "What’s the uptime on my machine?".into();
    entry.summary = "Uptime: 16 days, 10 hours, 56 minutes.".into();
    entry.duration_ms = 2875;
    entry.first_action_ms = Some(2874);
    entry.steps = vec!["desktop_report".into()];
    entry.target_window.clear();
    entry.model = "Haste Direct".into();
    entry.artifacts = DevArtifacts::default();
    entry
        .artifacts
        .report
        .attempts
        .push(haste_core::storage::events::Attempt {
            action: "desktop_report".into(),
            strategy: "haste".into(),
            code: "ok".into(),
            completed: 1,
            requested: 1,
            ms: 1,
        });
    state.expanded_receipt = Some(entry.id.clone());
    state.traces = Some(Ok(vec![Trace {
        id: entry.id.clone(),
        at_ms: entry.timestamp_unix_ms,
        source: Source::Home,
        origin: Some(Source::Home.origin(Activation::Click, Input::Voice)),
        destination: Some(haste_core::trace::Destination::local()),
        mode: Mode::Command,
        route: Route::Native,
        status: Status::Completed,
        intents: vec![Intent::Uptime],
        verification: Verification::Read,
        report: entry.artifacts.report.clone(),
        provider_cost: Some(0.0),
        warm: Some(true),
        timing: Timings {
            mic_ready_ms: Some(56.8),
            first_partial_ms: Some(1839.6),
            released_ms: Some(2700.0),
            final_text_ms: Some(2872.5),
            first_action_ms: Some(2873.5),
            total_ms: 2875.0,
            ..Default::default()
        },
        ..Default::default()
    }]));
    render_settings_png(&holo, &gpu, &mut renderer, &path, state)?;
    written.push(path);

    let path = out_dir.join("settings-history-failure.png");
    let mut state = demo_settings_state(Tab::History, false);
    let entry = &mut state.history[0];
    entry.transcript = "What’s running on my Mac?".into();
    entry.status = "stuck".into();
    entry.summary = "Unlock your Mac to check running apps.".into();
    entry.steps.clear();
    entry.target_window.clear();
    entry.model = "Haste Direct".into();
    entry.artifacts = DevArtifacts::default();
    entry
        .artifacts
        .report
        .attempts
        .push(haste_core::storage::events::Attempt {
            action: "desktop_report".into(),
            strategy: "haste".into(),
            code: "unavailable".into(),
            requested: 1,
            ms: 12,
            ..Default::default()
        });
    state.expanded_receipt = Some(entry.id.clone());
    #[cfg(target_os = "macos")]
    state.reveal_command("run-1".into());
    render_settings_png(&holo, &gpu, &mut renderer, &path, state)?;
    written.push(path);

    let path = out_dir.join("settings-history-dictation.png");
    let mut state = demo_settings_state(Tab::History, false);
    #[cfg(target_os = "macos")]
    state.history_filter(true);
    #[cfg(not(target_os = "macos"))]
    {
        state.show_dictated = true;
    }
    let now = haste_core::storage::now_unix_ms();
    state.dictated = [
        (
            "This is a dictation test where I’m talking",
            "brave",
            true,
            3,
        ),
        (
            "Ask the team to review the release notes before Friday",
            "slack",
            true,
            48,
        ),
        ("Move the pairing code above the fold", "code", false, 190),
    ]
    .into_iter()
    .map(
        |(text, app, inserted, minutes)| haste_core::storage::DictationEntry {
            id: format!("dictation-sample-{minutes}"),
            timestamp_unix_ms: now - minutes * 60_000,
            text: text.into(),
            app: app.into(),
            duration_ms: 2400,
            inserted,
        },
    )
    .collect();
    sample_dictation_receipt(&mut state);
    #[cfg(windows)]
    state
        .traces
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .push(Trace {
            id: "dictation-no-field".into(),
            at_ms: now - 15 * 60_000,
            mode: Mode::Dictate,
            source: Source::Shortcut,
            status: Status::Field,
            verification: Verification::NotRun,
            ..Default::default()
        });
    state.expanded_receipt = Some(state.dictated[0].id.clone());
    render_settings_png(&holo, &gpu, &mut renderer, &path, state)?;
    written.push(path);

    let path = out_dir.join("settings-voice-compare.png");
    let mut state = demo_settings_state(Tab::Voice, false);
    state.mic.mode = Some(MicrophoneMode::Compare);
    render_settings_png(&holo, &gpu, &mut renderer, &path, state)?;
    written.push(path);

    let mut ready = demo_settings_state(Tab::General, true);
    ready.speech_model.installed = true;
    ready.speech_model.name = haste_core::voice::MODEL_DISPLAY_NAME.into();
    ready.speech_model.source = "Hex models".into();
    let ready_path = out_dir.join("onboarding-local.png");
    render_settings_png(&holo, &gpu, &mut renderer, &ready_path, ready)?;
    written.push(ready_path);

    Ok(written)
}

#[test]
#[ignore = "requires a GPU"]
fn speech_lights_both_halves_of_the_matrix_without_touching_the_hare_or_shell() {
    let gpu = Gpu::headless();
    let mut renderer = Renderer::new(&gpu.device, format());
    renderer.set_srgb_blend(true);
    let holo = HoloPainter::new(&gpu.device, format());
    let mut state = PillOverlayState::new(false, PillCallbacks::default());
    state.set_pill_state(PillState::Listening {
        locked: false,
        command: false,
        partial: String::new(),
    });
    state.settle_geometry();
    let size = state.surface_size();
    let (w, h) = (size.0 as u32, size.1 as u32);
    let target = Offscreen::with_format(&gpu.device, w, h, format());
    let mut rt = Runtime::with_text(
        state,
        pill_view,
        size,
        Env::new(true, 1.0),
        new_text_system(),
    );
    rt.set_srgb_blend(true);
    rt.settle_all();
    rt.frame(0.0);
    renderer.upload_images(&gpu.device, &gpu.queue, &mut rt.images);
    renderer.prepare(
        &gpu.device,
        &gpu.queue,
        &mut rt.text.atlas,
        &rt.instances,
        (w, h),
    );
    let render = |state: &PillOverlayState| {
        holo.write_uniforms(&gpu.queue, &state.uniforms(size, 1.0));
        draw_pill(&gpu, &renderer, &holo, &target, [0.0; 4])
    };
    let silent = render(&rt.state);
    rt.state.voice_level = example_level(1.0);
    rt.state.advance(0.04, false);
    let loud = render(&rt.state);
    let mut lit = [0; 2];
    let (silent, _) = silent.as_chunks::<4>();
    let (loud, _) = loud.as_chunks::<4>();
    for (i, (a, b)) in silent.iter().zip(loud).enumerate() {
        assert_eq!(a[3], b[3], "speech changed the silhouette");
        if a == b {
            continue;
        }
        let x = (i % w as usize) as i32 - w as i32 / 2;
        let y = (i / w as usize) as i32 - h as i32 / 2;
        assert!(
            (-34..85).contains(&x) && (-16..16).contains(&y),
            "spill at {x},{y}"
        );
        if !(-2..2).contains(&y) && b[1] > a[1].saturating_add(40) {
            lit[usize::from(y >= 0)] += 1;
        }
    }
    assert!(
        lit.iter().all(|&n| n > 60),
        "missing voice response: {lit:?}"
    );
}
