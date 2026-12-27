//! A trace of published milestones, not a percentage or a prediction.
use super::{panes::ink, Item};
use crate::settings::controls::{Paint, ACTIVITY};
use rune::{el, icon, row, El, Icon};
use rune_theme_opencode::icons;

static TESTS: Icon = Icon {
    name: "haste-tests",
    view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' d='M2 3h8M3.5 3v15.5a2.5 2.5 0 0 0 5 0V3m-5 4h2m-2 4h2m-2 4h5M14 3h8m-6.5 0v15.5a2.5 2.5 0 0 0 5 0V3m-5 4h2m-2 4h2m-2 4h5'/>",
};

static EDIT: Icon = Icon {
    name: "haste-edit",
    view: 24.0,
    body: "<path fill='currentColor' d='m2 22 1-4L16 5l3 3L6 21zM17 4l2-2q1-1 2 0l1 1q1 1 0 2l-2 2z'/>",
};

pub(super) fn steps(item: &Item) -> &[String] {
    item.evidence.as_ref().map_or(&[], |report| &report.steps)
}

pub(super) fn editing(item: &Item) -> bool {
    matches!(
        steps(item).last().map(String::as_str),
        Some("Edit" | "Editing" | "Edited")
    )
}

pub(super) fn thread(p: Paint, item: &Item, width: f32) -> Option<El> {
    let steps = steps(item);
    if steps.len() < 2 {
        return None;
    }
    let (glyph, color) = match steps.last()?.as_str() {
        _ if editing(item) => (&EDIT, p.k.c.text_accent),
        "Test" | "Tests" | "Testing" => (&TESTS, ink(p, "working")),
        "Read" | "Reading" => (&crate::settings::controls::BOOK, ink(p, "working")),
        "PR" => (&icons::BRANCH, ink(p, "working")),
        _ => (&ACTIVITY, ink(p, &item.state)),
    };
    let muted = p.k.c.text_muted.alpha(0.82);
    let diameter = if width < 400.0 { 24.0 } else { 29.0 };
    let span = if steps.len() == 2 { 180.0 } else { 216.0 };
    let mut rail = row()
        .key("milestones")
        .role("img")
        .label(steps.join(", "))
        .w((width * 0.35).min(span))
        .center_y();
    for _ in 1..steps.len() {
        rail = rail
            .child(el().size(13.0, 13.0).radius(6.5).fill(muted))
            .child(el().h(2.5).grow(1.0).fill(muted));
    }
    Some(
        rail.child(
            el().size(diameter, diameter)
                .radius(diameter / 2.0)
                .center()
                .fill(color)
                .child(
                    icon(glyph, diameter * 0.58)
                        .color(p.k.c.bg_base)
                        .a11y_hidden(),
                ),
        ),
    )
}
