//! Headless GPU PNG renderer for Haste's UI surfaces (pill states, gliding
//! agent cursor, all 4 Settings tabs, and First-Run onboarding).
//!
//! Uses Rune's real `Gpu` + `Offscreen` + `Renderer` plus Haste's real WGSL
//! `HoloPainter` and `CursorPainter` so snapshots match desktop output pixel
//! for pixel.

use crate::cursor::{CursorPainter, CursorUniforms};
use crate::holo_painter::HoloPainter;
use crate::pill::{pill_view, PillCallbacks, PillOverlayState, HOLO_EFFECT_MARK, PILL_SURFACE};
use crate::settings::{view as settings_view, SettingsState, Tab, UiActions, WINDOW_SIZE};
use haste_core::auth::chatgpt::{ChatGptSession, MANAGE_USAGE_URL, PLAN_SCOPE};
use haste_core::error::{Error, Result};
use haste_core::overlay::PillState;
use haste_core::storage::{DevArtifacts, HistoryEntry, Settings};
use rune::render::{write_png, Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};
use rune::text::TextSystem;
use rune::{Env, Runtime};
use std::path::{Path, PathBuf};

fn format() -> rune::wgpu::TextureFormat {
    OFFSCREEN_FORMAT.remove_srgb_suffix()
}

fn new_text_system() -> TextSystem {
    TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES)
}
fn render_pill_png(
    gpu: &Gpu,
    renderer: &mut Renderer,
    holo: &HoloPainter,
    path: &Path,
    mut state: PillOverlayState,
) -> Result<()> {
    state.settle_geometry();
    let (w, h) = (PILL_SURFACE.0 as u32, PILL_SURFACE.1 as u32);
    let target = Offscreen::with_format(&gpu.device, w, h, format());

    let mut rt = Runtime::with_text(
        state,
        pill_view,
        PILL_SURFACE,
        Env::default(),
        new_text_system(),
    );
    rt.set_srgb_blend(true);
    rt.settle_all();
    rt.frame(0.0);

    let uniforms = rt.state.uniforms(PILL_SURFACE, 1.0);
    renderer.upload_images(&gpu.device, &gpu.queue, &mut rt.images);
    renderer.prepare(
        &gpu.device,
        &gpu.queue,
        &mut rt.text.atlas,
        &rt.instances,
        (w, h),
    );

    holo.write_uniforms(&gpu.queue, &uniforms);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    // Dark desktop backdrop so the outer holographic glow reads cleanly.
    let clear = [0.055, 0.062, 0.090, 1.0];
    renderer.draw_with(&mut encoder, &target.view, clear, &mut |pass, site| {
        if site.mark == HOLO_EFFECT_MARK {
            holo.draw_in_pass(pass);
        }
    });
    target.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let pixels = target.read(&gpu.device);
    write_png(path, w, h, &pixels)
        .map_err(|e| Error::new(format!("write {}: {e}", path.display())))
}

fn render_cursor_png(gpu: &Gpu, path: &Path) -> Result<()> {
    let (w, h) = (640u32, 320u32);
    let target = Offscreen::with_format(&gpu.device, w, h, format());
    let painter = CursorPainter::new(&gpu.device, format());
    let uniforms = CursorUniforms {
        meta: [w as f32, h as f32, 1.8, 1.0],
        arc0: [90.0, 235.0, 320.0, 70.0],
        arc1: [520.0, 145.0, 0.92, 0.35],
    };

    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    // Draw onto dark desktop canvas for visibility.
    painter.draw(&gpu.queue, &mut encoder, &target.view, &uniforms);
    target.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let mut pixels = target.read(&gpu.device);
    // Composite premultiplied cursor over a subtle obsidian desktop tint.
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        let inv = 1.0 - a;
        px[0] = (px[0] as f32 + 14.0 * inv).min(255.0) as u8;
        px[1] = (px[1] as f32 + 16.0 * inv).min(255.0) as u8;
        px[2] = (px[2] as f32 + 23.0 * inv).min(255.0) as u8;
        px[3] = 255;
    }
    write_png(path, w, h, &pixels)
        .map_err(|e| Error::new(format!("write {}: {e}", path.display())))
}

fn render_settings_png(
    gpu: &Gpu,
    renderer: &mut Renderer,
    path: &Path,
    state: SettingsState,
) -> Result<()> {
    let (w, h) = (WINDOW_SIZE.0 as u32, WINDOW_SIZE.1 as u32);
    let target = Offscreen::with_format(&gpu.device, w, h, format());
    let mut rt = Runtime::with_text(
        state,
        settings_view,
        WINDOW_SIZE,
        Env::default(),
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
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.draw(&mut encoder, &target.view, rt.clear_color());
    target.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let pixels = target.read(&gpu.device);
    write_png(path, w, h, &pixels)
        .map_err(|e| Error::new(format!("write {}: {e}", path.display())))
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
            steps: vec!["cdp_snapshot".into(), "cdp_type".into()],
            artifacts: DevArtifacts::default(),
        },
    ]
}

fn demo_settings_state(tab: Tab, first_run: bool) -> SettingsState {
    let mut settings = Settings::default();
    settings.first_run_complete = !first_run;
    let mut st = SettingsState::new(settings, sample_history(), UiActions::default());
    st.tab = tab;
    st.cua_status = "cua-driver 0.70.0 · 48 background tools ready".into();
    st.compi_status = "Connected (protocol v50)".into();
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
    let pill_cases: Vec<(&str, PillState, bool, f32, f32)> = vec![
        (
            "pill-listening.png",
            PillState::Listening {
                locked: false,
                partial: "Reproduce the checkout bug in Chrome and grab console errors".into(),
            },
            false,
            0.78,
            1.2,
        ),
        (
            "pill-locked.png",
            PillState::Listening {
                locked: true,
                partial: "Open GitHub OAuth settings and register localhost 3000".into(),
            },
            false,
            0.48,
            2.4,
        ),
        (
            "pill-working.png",
            PillState::ToolRunning {
                tool: "cdp_logs".into(),
            },
            true,
            0.0,
            1.8,
        ),
        (
            "pill-approval.png",
            PillState::NeedsApproval {
                action: "cdp_click button[data-action='submit'] — Create OAuth App".into(),
            },
            true,
            0.0,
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
            0.0,
            0.5,
        ),
        (
            "pill-limit.png",
            PillState::Limit {
                reason: "ChatGPT plan usage limit reached".into(),
                manage_usage_url: Some(MANAGE_USAGE_URL.into()),
            },
            true,
            0.0,
            0.8,
        ),
    ];

    for (file, pill_state, pinned, level, phase) in pill_cases {
        let mut st = PillOverlayState::new(pinned, PillCallbacks::default());
        st.set_pill_state(pill_state);
        st.voice_level = level;
        st.phase = phase;
        let path = out_dir.join(file);
        render_pill_png(&gpu, &mut renderer, &holo, &path, st)?;
        written.push(path);
    }

    // 2. Agent cursor + iridescent trail
    let cursor_path = out_dir.join("cursor-glide.png");
    render_cursor_png(&gpu, &cursor_path)?;
    written.push(cursor_path);

    // 3. Settings tabs + First-Run onboarding
    let window_cases = [
        ("settings-general.png", Tab::General, false),
        ("settings-model.png", Tab::Model, false),
        ("settings-safety.png", Tab::Safety, false),
        ("settings-history.png", Tab::History, false),
        ("onboarding.png", Tab::General, true),
    ];
    for (file, tab, first_run) in window_cases {
        let path = out_dir.join(file);
        render_settings_png(&gpu, &mut renderer, &path, demo_settings_state(tab, first_run))?;
        written.push(path);
    }

    Ok(written)
}
