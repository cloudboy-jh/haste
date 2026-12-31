//! The command-hold highlight. The sampler owns the pointer; this surface only paints.

use haste_core::platform::native::pointing::Target;
use rune::{
    el, icon, row, text, Color, Cx, DisplayTarget, El, ElementShader, Family, KeyPolicy, Live,
    OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, ShaderSpec, Shadow,
    TextStyle, Tween,
};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

// Display-local points, [left, top, width, height].
type Rect = [f32; 4];
const TAG_HEIGHT: f32 = 32.0;
const MARGIN: f32 = 8.0;
const APP: TextStyle = TextStyle::new(12.5, 550.0)
    .family(Family::Named("Geist"))
    .lh(18.0);
const ROLE: TextStyle = TextStyle::new(12.5, 400.0)
    .family(Family::Named("Geist"))
    .lh(18.0);
static FOIL: LazyLock<ShaderSpec> =
    LazyLock::new(|| ShaderSpec::new(include_str!("pointing/foil.wgsl")));

struct Location {
    display: DisplayTarget,
    rect: Rect,
    pointer_y: f32,
}

fn locate(display: rune::Display, target: &Target) -> Option<Location> {
    let (x, y) = target.point;
    let [left, top, right, bottom] = target.bounds;
    if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
        return None;
    }
    // Desktop origins are physical, including on the negative side of a DPI boundary.
    let (ox, oy) = display.position;
    let (w, h) = display.size;
    let dx = x.saturating_sub(ox) as u32;
    let dy = y.saturating_sub(oy) as u32;
    if dx >= w || dy >= h {
        return None;
    }
    let scale = display.scale as f32;
    let x = |edge: i32| edge.saturating_sub(ox) as f32 / scale;
    let y = |edge: i32| edge.saturating_sub(oy) as f32 / scale;
    // Give small controls breathing room without expanding a whole window.
    let pad = if y(bottom) - y(top) < 120.0 { 5.0 } else { 0.0 };
    let l = (x(left) - pad).max(0.0);
    let t = (y(top) - pad).max(0.0);
    let r = (x(right) + pad).min(w as f32 / scale);
    let b = (y(bottom) + pad).min(h as f32 / scale);
    Some(Location {
        display: match display.id {
            Some(id) => DisplayTarget::Id(id),
            None if display.primary => DisplayTarget::Primary,
            None => return None,
        },
        rect: [l, t, r - l, b - t],
        pointer_y: dy as f32 / scale,
    })
}

fn tag_origin(loc: &Location, (w, h): (f32, f32), width: f32) -> (f32, f32) {
    let [x, y, tw, th] = loc.rect;
    let max_x = (w - MARGIN - width).max(MARGIN);
    let max_y = (h - MARGIN - TAG_HEIGHT).max(MARGIN);
    let center = (y + (th - TAG_HEIGHT) * 0.5).clamp(MARGIN, max_y);
    if x + tw + 10.0 <= max_x {
        return (x + tw + 10.0, center);
    }
    let align = if th >= 120.0 { x } else { x + tw - width }.clamp(MARGIN, max_x);
    if y - TAG_HEIGHT - 7.0 >= MARGIN {
        return (align, y - TAG_HEIGHT - 7.0);
    }
    if y + th + 7.0 <= max_y {
        return (align, y + th + 7.0);
    }
    if x - width - 10.0 >= MARGIN {
        return (x - width - 10.0, center);
    }
    // A maximized window leaves no outside edge. Keep the caption away from the pointer.
    (
        align,
        if loc.pointer_y < h * 0.5 {
            max_y
        } else {
            MARGIN
        },
    )
}

struct Highlight {
    loc: Location,
    placed: bool,
    app: String,
    role: String,
    holographic: bool,
    reduce_motion: bool,
    drawn: Live<Rect>,
    glide: Tween<Rect>,
    fade: Tween<f32>,
    tag_fade: Tween<f32>,
    lift: Tween<[f32; 2]>,
}

#[derive(Default)]
pub(crate) struct State {
    active: Option<Highlight>,
    // A dwell gap hides everything. Only the last painted geometry can carry over.
    previous: Option<(DisplayTarget, Rect, Instant)>,
}

impl State {
    fn clear(&mut self, now: Instant) {
        if let Some(old) = self.active.take().filter(|old| old.placed) {
            self.previous = Some((old.loc.display, old.drawn.get(), now));
        }
    }

    fn select(
        &mut self,
        loc: Location,
        target: Target,
        holographic: bool,
        reduce_motion: bool,
        now: Instant,
    ) -> bool {
        let placed = self
            .active
            .as_ref()
            .is_some_and(|a| a.placed && a.loc.display == loc.display);
        self.clear(now);
        let from = self.previous.take().and_then(|(display, rect, hidden)| {
            (display == loc.display && now.duration_since(hidden) <= Duration::from_millis(400))
                .then_some(rect)
        });
        let start = from.unwrap_or(loc.rect);
        self.active = Some(Highlight {
            drawn: Live::new(start),
            glide: Tween::linear(start, loc.rect, Duration::from_millis(145)),
            fade: Tween::linear(f32::from(from.is_some()), 1.0, Duration::from_millis(95)),
            tag_fade: Tween::linear(0.0, 1.0, Duration::from_millis(130)),
            lift: Tween::linear([0.0, 3.0], [0.0; 2], Duration::from_millis(130)),
            loc,
            placed,
            app: target.app,
            role: target.role,
            holographic,
            reduce_motion,
        });
        placed
    }
}

pub(crate) fn show(
    handle: &OverlayHandle<State>,
    target: Option<Target>,
    holographic: bool,
    reduce_motion: bool,
) {
    let host = handle.clone();
    if target.is_none() {
        handle.hide();
    }
    handle.update(move |s, _| {
        // Rune's display list is UI-thread-only. A monitor gap is a dismissal too.
        let located = target.and_then(|t| {
            rune::displays()
                .into_iter()
                .find_map(|d| locate(d, &t))
                .map(|loc| (loc, t))
        });
        let Some((loc, target)) = located else {
            s.clear(Instant::now());
            // Supersede a show queued earlier in the very same event-loop turn.
            host.hide();
            return;
        };
        let display = loc.display.clone();
        if s.select(loc, target, holographic, reduce_motion, Instant::now()) {
            return;
        }
        host.set_display(display.clone());
        host.show();
        // Placement is applied before the next update queue, not during this one.
        host.update(move |s, _| {
            if let Some(highlight) = &mut s.active {
                highlight.placed = highlight.loc.display == display;
            }
        });
    });
}

fn glyph(app: &str) -> El {
    use crate::settings::controls::{BRAVE, CHROME, MONITOR};
    let symbol = match app {
        "Chrome" | "Google Chrome" => &CHROME,
        "Brave" | "Brave Browser" => &BRAVE,
        "Terminal" | "Windows Terminal" | "WindowsTerminal" | "PowerShell" => {
            &rune_theme_opencode::icons::TERMINAL
        }
        _ => &MONITOR,
    };
    icon(symbol, 17.0).color(Color::srgb(0xd6d7e8))
}

fn rim(border: El, holographic: bool, reduced: bool) -> El {
    if holographic {
        border.shader(ElementShader::new(&*FOIL).clock(!reduced))
    } else {
        border
    }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let root = el().w_full().h_full().inert().a11y_hidden();
    let Some(a) = s.active.as_ref().filter(|a| a.placed) else {
        return root;
    };
    let reduced = a.reduce_motion || cx.system_reduced_motion() || cx.is_reduced_motion();
    if reduced {
        cx.reduced_motion(true);
    }
    let [x, y, w, h] = a.loc.rect;
    let outline = || {
        let shape = el()
            .pin(Some(x), Some(y), None, None)
            .size(w, h)
            .radius(8.0);
        if reduced {
            shape
        } else {
            shape.live_rect(&a.glide).live_opacity(&a.fade)
        }
    };
    let fill = outline()
        .drawn_rect_into(&a.drawn)
        .linear_gradient(
            115.0_f32.to_radians(),
            [
                (0.0, Color::srgb(0xb5adfc).alpha(0.153)),
                (0.6, Color::srgb(0xceb2ff).alpha(0.098)),
                (1.0, Color::srgb(0x8db9ff).alpha(0.133)),
            ],
        )
        .box_shadow(Shadow {
            inset: true,
            blur: 20.0,
            color: Color::srgb(0xb4a8ff).alpha(0.086),
            ..Default::default()
        })
        .shadow(0.0, 15.0, Color::srgb(0x938bff).alpha(0.15))
        .shadow(0.0, 2.0, Color::srgb(0x18142b))
        .shadow_outside();
    let edge = Color::srgb(0xb7a1ff);
    let root = root
        .child(fill)
        .child(rim(outline().border(1.5, edge), a.holographic, reduced));

    let viewport = cx.window_size();
    let available = viewport.0 - MARGIN * 2.0;
    if available < 80.0 || viewport.1 < TAG_HEIGHT + MARGIN * 2.0 {
        return root;
    }
    let measure = |s: &str, style| rune::text::measure(s, &[], style, None).0.ceil();
    let width = (9.0
        + 17.0
        + 3.0 * 7.0
        + 12.0
        + measure(&a.app, APP)
        + measure("·", ROLE)
        + measure(&a.role, ROLE))
    .min(available);
    let (x, y) = tag_origin(&a.loc, viewport, width);
    let muted = Color::srgb(0xc5c6d8);
    let mut tag = row()
        .pin(Some(x), Some(y), None, None)
        .size(width, TAG_HEIGHT)
        .radius(TAG_HEIGHT * 0.5)
        .fill(Color::srgb(0x0d0d16))
        .shadow(5.0, 16.0, Color::srgb(0x07081a).alpha(0.33))
        .shadow(1.0, 3.0, Color::srgb(0x07081a).alpha(0.33))
        .center_y()
        .pl(9.0)
        .pr(12.0)
        .gap(7.0)
        .child(glyph(&a.app))
        .child(
            text(a.app.as_str())
                .font(APP)
                .color(crate::palette::PEARL_TEXT)
                .shrink()
                .truncate(),
        )
        .child(text("·").font(ROLE).color(muted))
        .child(
            text(a.role.as_str())
                .font(ROLE)
                .color(muted)
                .shrink()
                .truncate(),
        )
        .child(rim(
            el().pin(Some(0.0), Some(0.0), None, None)
                .size(width, TAG_HEIGHT)
                .radius(TAG_HEIGHT * 0.5)
                .border(1.0, edge.alpha(0.8)),
            a.holographic,
            reduced,
        ));
    if !reduced {
        tag = tag.live_opacity(&a.tag_fade).live_offset(&a.lift);
    }
    root.child(tag)
}

pub(crate) fn install<S: 'static>(app: &mut rune::App<S>) -> OverlayHandle<State> {
    let spec = OverlaySpec::new("haste-pointing", (1.0, 1.0), view)
        .interactive(false)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            input: OverlayInput::None,
            keys: KeyPolicy::None,
            exclude_from_capture: true,
            ..Default::default()
        })
        .animate_reveal()
        .release_gpu_after(Duration::from_secs(2))
        .srgb_blend(true);
    app.overlay(spec, State::default())
}

#[cfg(test)]
mod tests;
