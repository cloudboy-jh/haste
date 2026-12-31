use super::*;
use rune::render::{write_png, Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};
use rune::{Env, Runtime};

fn terminal(point: (i32, i32), bounds: [i32; 4]) -> Target {
    Target {
        point,
        bounds,
        app: "Terminal".into(),
        role: "Text".into(),
    }
}

fn monitor() -> rune::Display {
    rune::Display {
        id: Some(rune::DisplayId::from_raw(2)),
        name: None,
        primary: false,
        position: (-2400, -300),
        size: (2400, 1500),
        scale: 1.5,
    }
}

#[test]
fn spanning_target_is_clipped_to_the_pointers_monitor_before_scaling() {
    let mut t = terminal((-1, 0), [-300, -420, 220, 300]);
    let left = locate(monitor(), &t).unwrap();
    assert_eq!(left.rect, [1400.0, 0.0, 200.0, 400.0]);
    assert_eq!(left.pointer_y, 200.0);

    t.point.0 = 0;
    assert!(locate(monitor(), &t).is_none());
    let primary = rune::Display {
        id: None,
        primary: true,
        position: (0, 0),
        scale: 1.25,
        ..monitor()
    };
    let right = locate(primary, &t).unwrap();
    assert_eq!(right.rect, [0.0, 0.0, 176.0, 240.0]);
}

#[test]
fn padding_stays_on_screen_and_exclusive_edges_do_not_select_a_neighbour() {
    let mut t = terminal((-1, 1199), [-90, 1170, 0, 1200]);
    assert_eq!(
        locate(monitor(), &t).unwrap().rect,
        [1535.0, 975.0, 65.0, 25.0]
    );
    t.bounds[2] = -1;
    assert!(locate(monitor(), &t).is_none());
}

#[test]
fn caption_flips_at_the_right_edge_and_avoids_the_point_on_full_screen() {
    let viewport = (800.0, 600.0);
    let mut loc = Location {
        display: DisplayTarget::Primary,
        rect: [725.0, 0.0, 75.0, 32.0],
        pointer_y: 10.0,
    };
    assert_eq!(tag_origin(&loc, viewport, 180.0), (612.0, 39.0));
    loc.rect = [725.0, 0.0, 75.0, 600.0];
    assert_eq!(tag_origin(&loc, viewport, 180.0), (535.0, 284.0));
    loc.rect = [0.0, 0.0, 800.0, 600.0];
    assert_eq!(tag_origin(&loc, viewport, 180.0), (8.0, 560.0));
}

#[test]
fn dismissal_only_carries_a_recent_same_monitor_frame_into_the_next_glide() {
    let now = Instant::now();
    let first = terminal((-1800, 90), [-1899, 60, -1701, 120]);
    let second = terminal((-600, 300), [-699, 270, -501, 330]);
    let old = locate(monitor(), &first).unwrap().rect;
    let new = locate(monitor(), &second).unwrap().rect;
    for (ms, same, config, system) in [
        (200, true, false, false),
        (410, true, false, false),
        (200, false, false, false),
        (200, true, true, false),
        (200, true, false, true),
    ] {
        let mut s = State::default();
        s.select(
            locate(monitor(), &first).unwrap(),
            first.clone(),
            false,
            false,
            now,
        );
        s.active.as_mut().unwrap().placed = true;
        s.clear(now);
        assert!(s.active.is_none());
        let mut loc = locate(monitor(), &second).unwrap();
        if !same {
            loc.display = DisplayTarget::Primary;
        }
        s.select(
            loc,
            second.clone(),
            false,
            config,
            now + Duration::from_millis(ms),
        );
        s.active.as_mut().unwrap().placed = true;
        let mut rt = Runtime::with_text(
            s,
            view,
            (1600.0, 1000.0),
            Env::new(true, 1.0),
            rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.set_system_reduced_motion(system);
        rt.frame(0.0);
        rt.frame(0.06);
        let drawn = rt.state.active.as_ref().unwrap().drawn.get();
        if ms == 200 && same && !config && !system {
            assert!(old[0] < drawn[0] && drawn[0] < new[0]);
            rt.frame(0.1);
            assert_eq!(rt.state.active.as_ref().unwrap().drawn.get(), new);
        } else {
            assert_eq!(drawn, new);
        }
    }
}

// A synthetic backdrop: only the same Rune view as the live overlay paints the selection.
fn fixture(s: &State, cx: &mut Cx<State>) -> El {
    let line = |y, label: &str, color| {
        text(label)
            .pin(Some(48.0), Some(y), None, None)
            .font(TextStyle::new(17.0, 400.0).family(Family::Mono).lh(28.0))
            .color(Color::srgb(color))
    };
    el().w_full()
        .h_full()
        .fill(Color::srgb(0x101117))
        .child(line(
            14.0,
            "FAILED  workspace::restore_panes::keeps_folder",
            0xff8899,
        ))
        .child(line(42.0, "at src/workspace.rs:148:9", 0x9b9eb3))
        .child(line(
            91.0,
            "assertion failed: right pane reopened in the wrong folder",
            0xe3e6f3,
        ))
        .child(line(119.0, r"expected  C:\dev\haste\ui", 0x87e6c1))
        .child(line(147.0, r"actual    C:\dev\haste", 0xff8899))
        .child(line(
            200.0,
            "test result: FAILED. 18 passed; 1 failed; 0 ignored",
            0xe3e6f3,
        ))
        .child(view(s, cx))
}

#[test]
#[ignore = "writes target/haste-snaps/pointing.png using the headless GPU"]
fn render_pointing() {
    let display = rune::Display {
        position: (0, 0),
        size: (1800, 480),
        scale: 2.0,
        ..monitor()
    };
    let target = terminal((640, 220), [96, 174, 1256, 358]);
    let mut state = State::default();
    state.select(
        locate(display, &target).unwrap(),
        target,
        true,
        true,
        Instant::now(),
    );
    state.active.as_mut().unwrap().placed = true;
    let mut rt = Runtime::with_text(
        state,
        fixture,
        (900.0, 240.0),
        Env::new(true, 2.0),
        rune::text::TextSystem::new(crate::pill::FONTS, rune_theme_opencode::FAMILIES),
    );
    rt.set_srgb_blend(true);
    rt.settle_all();
    rt.frame(0.0);
    let gpu = Gpu::headless();
    let format = OFFSCREEN_FORMAT.remove_srgb_suffix();
    let mut renderer = Renderer::new(&gpu.device, format);
    renderer.set_srgb_blend(true);
    let surface = Offscreen::with_format(&gpu.device, 1800, 480, format);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &surface, &mut rt);
    let pixels = surface.read(&gpu.device);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/haste-snaps/pointing.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_png(&path, 1800, 480, &pixels).unwrap();
    assert_eq!(
        renderer.shader_status(&gpu.device, &FOIL),
        rune::ShaderStatus::Ready
    );
}
