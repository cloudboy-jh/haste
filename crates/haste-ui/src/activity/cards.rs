use super::*;
use crate::settings::controls::{Paint, NEXT};
use rune::{col, el, icon, row, spacer, text, El, ScrollSnapAlign, ScrollSnapType, TextStyle, Tx};

const WIDTH: f32 = 500.0;
const GAP: f32 = 16.0;

impl Workspace {
    pub(crate) fn attention(&self) -> usize {
        self.snapshot().map_or(0, |feed| {
            feed.items.iter().filter(|i| section(i) == 0).count()
        })
    }
}

pub(crate) fn cards(s: &SettingsState, p: Paint) -> Option<El> {
    let w = &s.workspace;
    let feed = w.snapshot()?;
    let now = haste_core::storage::now_unix_ms();
    let mut strip = row().gap(GAP);
    let mut index = 0;
    let mut count = 0;
    for item in feed
        .items
        .iter()
        .filter(|i| match i.state.as_str() {
            "idle" => false,
            "finished" | "cancelled" => {
                i.updated_ms > 0 && now.saturating_sub(i.updated_ms) < 3_600_000
            }
            _ => true,
        })
        .take(8)
    {
        if w.card.as_deref() == Some(&item.id) {
            index = count;
        }
        strip = strip.child(card(item, p));
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let viewport = col()
        .key("home-cards")
        .size(WIDTH, 132.0)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_snap_type(ScrollSnapType::x_mandatory())
        .scroll_padding(0.0)
        .on_scroll_snap_if(|s: &mut SettingsState, key| {
            if s.workspace.card.as_deref() == key {
                return false;
            }
            s.workspace.card = key.map(str::to_owned);
            true
        })
        .child(strip);
    let mut deck = col().center().gap(6.0).child(viewport);
    if count > 1 {
        let mut pages = row().center_y().gap(3.0);
        for n in 0..count {
            let active = index == n;
            pages = pages.child(
                el().key(format!("card-{n}"))
                    .size(26.0, 26.0)
                    .center()
                    .role("button")
                    .label(format!("Task {} of {count}", n + 1))
                    .checked(active)
                    .focusable(true)
                    .focus_ring(1.5, -1.0, p.k.c.border_focus)
                    .radius(13.0)
                    .hover(p.k.c.hover)
                    .on_press(move |_: &mut SettingsState, tx: &mut Tx| {
                        tx.scroll_to_x("home-cards", n as f32 * (WIDTH + GAP))
                    })
                    .child(
                        el().size(if active { 18.0 } else { 6.0 }, 6.0)
                            .radius(3.0)
                            .fill(if active {
                                p.k.c.text_accent
                            } else {
                                p.k.c.icon_muted.alpha(0.55)
                            }),
                    ),
            );
        }
        deck = deck.child(pages);
    }
    Some(deck)
}

fn card(item: &Item, p: Paint) -> El {
    let k = p.k;
    let ink = panes::ink(p, &item.state);
    let identity = panes::identity(item);
    let mut byline = identity.to_owned();
    if let Some(project) = &item.project {
        byline.push_str("  ·  ");
        byline.push_str(project);
    }
    byline.push_str("  ·  This Mac");
    let id = item.id.clone();
    let revision = item.revision.clone();
    let header = row()
        .center_y()
        .gap(12.0)
        .child(panes::tile(identity, 36.0))
        .child(
            text(byline)
                .font(k.ty.ui_medium)
                .color(k.c.text_muted)
                .min_w(0.0)
                .truncate(),
        )
        .child(spacer())
        .child(
            text(panes::status(&item.state))
                .font(k.ty.ui_medium)
                .color(ink)
                .px(10.0)
                .py(4.0)
                .radius(10.0)
                .fill(ink.alpha(0.10)),
        )
        .child(icon(&NEXT, 14.0).color(k.c.icon_muted));
    col()
        .key(&item.id)
        .size(WIDTH, 128.0)
        .scroll_snap_align(ScrollSnapAlign::Start)
        .role("button")
        .label(format!("Open {} in Activity", item.title))
        .focusable(true)
        .focus_ring(1.5, -1.0, k.c.border_focus)
        .radius(20.0)
        .border(p.hair, ink.alpha(0.25))
        .fill(k.c.layer_01)
        .hover(k.c.layer_02)
        .press(k.c.pressed)
        .px(22.0)
        .py(16.0)
        .gap(6.0)
        .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
            s.navigate(Tab::Activity);
            s.workspace.select(Some(id.clone()));
            // The source may have changed between pointer down and release.
            if s.workspace.reviewed.as_ref() != Some(&revision) {
                s.workspace.reviewed = None;
            }
            tx.scroll_into_view_in("work", format!("work-{id}"));
        })
        .child(header)
        .child(
            text(&item.title)
                .font(TextStyle::new(20.0, 620.0).lh(26.0))
                .color(k.c.text_base)
                .truncate(),
        )
        .child(
            text(&item.detail)
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .truncate(),
        )
}
