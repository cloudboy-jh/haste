//! Choose the dev window's display before creating the native window. A move
//! after opening briefly shows Settings on whichever display Windows chose.
use crate::settings::WINDOW_SIZE;
use rune::{App, Display, WindowPlacement, WindowSpec};

fn leftmost(displays: &[Display]) -> Option<usize> {
    (0..displays.len()).min_by_key(|&i| displays[i].position)
}

pub(crate) fn index(displays: &[Display]) -> Option<usize> {
    std::env::var_os("HASTE_INSTANCE")?;
    leftmost(displays)
}

fn placement(display: &Display) -> WindowPlacement {
    let ((x, y), (w, h)) = display.work_area();
    let scale = display.scale;
    let px = |points: f32| (f64::from(points) * scale).round() as u32;
    // Reserve room for native resize borders and the caption above the content.
    let width = px(WINDOW_SIZE.0).min(w.saturating_sub(px(40.0)));
    let height = px(WINDOW_SIZE.1).min(h.saturating_sub(px(72.0)));
    WindowPlacement {
        position: (
            x + ((w - width) / 2) as i32,
            y + ((h - height).saturating_sub(px(32.0)) / 2) as i32,
        ),
        content_size: (width, height),
        scale,
        ..Default::default()
    }
}

pub(crate) fn run<S: 'static>(app: App<S>) {
    if std::env::var_os("HASTE_INSTANCE").is_none() {
        return app.run();
    }
    rune::run_windows_with_args(Default::default(), [], move |displays| {
        let i = leftmost(displays).expect("no display available for Haste development");
        let window = app.window_placement(placement(&displays[i]));
        [WindowSpec::from_app("haste", window)]
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_uses_the_left_monitors_own_origin_and_scale() {
        let right = Display {
            id: None,
            name: None,
            position: (0, 0),
            size: (3840, 2160),
            scale: 1.5,
            primary: true,
        };
        let left = Display {
            position: (-1920, -240),
            size: (1920, 1080),
            scale: 1.25,
            primary: false,
            ..right.clone()
        };
        let displays = [right, left];
        let p = placement(&displays[leftmost(&displays).unwrap()]);
        assert_eq!(p.content_size.0, (WINDOW_SIZE.0 * 1.25).round() as u32);
        assert!(p.position.0 >= -1920 && p.position.0 + p.content_size.0 as i32 <= 0);
        assert!(p.position.1 >= -240 && p.position.1 + p.content_size.1 as i32 <= 840);
        assert_eq!(leftmost(&displays[..1]), Some(0));
    }
}
