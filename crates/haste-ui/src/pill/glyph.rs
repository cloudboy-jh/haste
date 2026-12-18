use super::*;

// Static names keep Rune's raster cache shared across rows and rebuilds.
macro_rules! paths {
    ($($name:ident: $d:literal),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub(super) enum Glyph { $($name),+ }

        pub(super) fn glyph(icon: Glyph, tint: Color) -> El {
            let path = match icon {
                $(Glyph::$name => &rune::Icon {
                    name: concat!("haste-pill-", stringify!($name)),
                    view: 24.0,
                    body: concat!("<path fill='none' stroke='currentColor' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round' d='", $d, "'/>")
                }),+
            };
            rune::icon(path, 16.0).color(tint).a11y_hidden()
        }
    };
}

paths! {
    Close: "M5 5l14 14M19 5L5 19",
    Settings: "M10 2h4l.6 2.4 2 .9 2.1-1.2 2.2 3.8-2 1.7a8 8 0 0 1 0 4.8l2 1.7-2.2 3.8-2.1-1.2-2 .9L14 22h-4l-.6-2.4-2-.9-2.1 1.2-2.2-3.8 2-1.7a8 8 0 0 1 0-4.8l-2-1.7 2.2-3.8 2.1 1.2 2-.9Z M15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0Z",
    EyeOff: "M3 3l18 18M9.5 5.4Q10.7 5 12 5q6 0 10 7-1 2-3 4M6 7Q3.5 9 2 12q4 7 10 7 3 0 5-1.5M10 10a3 3 0 0 0 4 4",
    Expand: "M14 4h6v6m0-6-7 7M4 14v6h6m-6 0 7-7",
    Collapse: "M20 4l-6 6m0-6v6h6M4 20l6-6m0 6v-6H4",
    Copy: "M9 8h10q2 0 2 2v9q0 2-2 2H9q-2 0-2-2v-9q0-2 2-2ZM3 15V5q0-2 2-2h10",
    Check: "M4 12l5 5L20 6",
    Pause: "M8 5v14m8-14v14",
    Resume: "M6 4l13 8-13 8Z",
    Steer: "M3 10L21 3l-7 18-3-8Z M11 13l10-10",
    Stop: "M7 5h10q2 0 2 2v10q0 2-2 2H7q-2 0-2-2V7q0-2 2-2Z",
    App: "M3 3h7v7H3ZM14 14h7v7h-7ZM3 14h7v7H3ZM14 6.5h7M17.5 3v7",
    Browser: "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM3 9h18M6 6.5h.1m3 0h.1",
    Search: "M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0ZM16 16l5 5",
    Code: "M7 7l-5 5 5 5M17 7l5 5-5 5M14 4l-4 16",
    Question: "M4 18V7q0-3 3-3h10q3 0 3 3v8q0 3-3 3h-8l-5 3ZM8 10h8M8 14h4",
    Arrow: "M5 12h14m-6-6 6 6-6 6",
    Tasks: "M4 6h1m4 0h11M4 12h1m4 0h11M4 18h1m4 0h11",
    Alert: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 7v6m0 4v.1",
}

pub(super) fn icon_button(
    key: &str,
    label: &str,
    icon: Glyph,
    tint: Color,
    handler: impl Fn(&mut PillOverlayState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .label(label)
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .hover(PEARL_TEXT.alpha(0.09))
        .press(PEARL_TEXT.alpha(0.15))
        .cursor(Cursor::Pointer)
        .on_press(handler)
        .child(glyph(icon, tint))
}
