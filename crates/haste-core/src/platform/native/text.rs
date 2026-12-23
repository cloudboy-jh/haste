use super::Field;
use crate::error::{Error, Result};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub(super) const LIMIT: usize = 1024 * 1024;

pub(super) fn invalid_selection() -> Error {
    Error::new("Haste can’t tell where to type. Click once in a plain text box and try again.")
}

/// Chromium and other providers can expose LF in ValuePattern and CRLF in
/// TextPattern (or vice versa). Map boundaries into the original value,
/// without normalizing or rewriting any part outside the selection.
#[cfg(any(windows, test))]
pub(super) fn strip_range<'a>(value: &'a str, range: &str) -> Result<&'a str> {
    if let Some(rest) = value.strip_prefix(range) {
        if range.ends_with('\r') && rest.starts_with('\n') {
            return Err(invalid_selection());
        }
        return Ok(rest);
    }
    let mut rest = value;
    for part in range.split_inclusive('\n') {
        if let Some(line) = part.strip_suffix('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            rest = rest
                .strip_prefix(line)
                .and_then(|s| s.strip_prefix("\r\n").or_else(|| s.strip_prefix('\n')))
                .ok_or_else(invalid_selection)?;
        } else {
            rest = rest.strip_prefix(part).ok_or_else(invalid_selection)?;
            if part.ends_with('\r') && rest.starts_with('\n') {
                return Err(invalid_selection());
            }
        }
    }
    Ok(rest)
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub value: String,
    pub selection: Range<usize>,
}

impl Snapshot {
    /// EDIT positions count UTF-16 units, not bytes. RichEdit counts a paragraph
    /// break as one unit even when WM_GETTEXT expands it to CRLF.
    #[cfg(any(windows, test))]
    pub fn native(mut units: Vec<u16>, start: usize, end: usize, rich: bool) -> Result<Self> {
        if rich {
            let mut cr = false;
            units.retain_mut(|unit| {
                let skip = cr && *unit == 10;
                cr = *unit == 13;
                if cr {
                    *unit = 10;
                }
                !skip
            });
        }
        let value = String::from_utf16(&units).map_err(|_| invalid_selection())?;
        Self::utf16_range(value, start, end)
    }

    pub(super) fn utf16_range(value: String, start: usize, end: usize) -> Result<Self> {
        let mut utf16 = 0;
        let mut left = None;
        for (pos, ch) in value.char_indices().chain([(value.len(), '\0')]) {
            if utf16 == start {
                left = Some(pos);
            }
            if utf16 == end {
                return Ok(Self {
                    value,
                    selection: left.ok_or_else(invalid_selection)?..pos,
                });
            }
            utf16 += ch.len_utf16();
        }
        Err(invalid_selection())
    }

    /// TextPattern positions are opaque. Accept them only if the ranges form
    /// an exact partition of ValuePattern's independently obtained plain text.
    #[cfg(any(windows, test))]
    pub fn uia(value: String, before: &str, selected: &str, after: &str) -> Result<Self> {
        if value.contains(['\0', '\u{fffc}']) {
            return Err(invalid_selection());
        }
        let rest = strip_range(&value, before)?;
        let start = value.len() - rest.len();
        let rest = strip_range(rest, selected)?;
        let end = value.len() - rest.len();
        if !strip_range(rest, after)?.is_empty() {
            return Err(invalid_selection());
        }
        Ok(Self {
            value,
            selection: start..end,
        })
    }

    pub fn capture(
        &self,
        pid: u32,
        window_id: u64,
        thread: u32,
        focus_handle: u64,
        runtime_id: Vec<i32>,
        window_fallback: bool,
    ) -> Field {
        Field {
            pid,
            window_id,
            thread,
            focus_handle,
            runtime_id,
            digest: Sha256::digest(self.value.as_bytes()).into(),
            selection: Some(self.selection.clone()),
            #[cfg(target_os = "macos")]
            original: None,
            adjacent: (
                self.value[..self.selection.start].chars().next_back(),
                self.value[self.selection.end..].chars().next(),
            ),
            window_fallback,
        }
    }

    pub fn replace(&self, text: &str) -> Result<Self> {
        let size = self.value.len() - self.selection.len() + text.len();
        if size > LIMIT {
            return Err(Error::new(
                "This document is too large. Try a smaller text box.",
            ));
        }
        let mut value = String::with_capacity(size);
        value.push_str(&self.value[..self.selection.start]);
        value.push_str(text);
        let caret = value.len();
        value.push_str(&self.value[self.selection.end..]);
        Ok(Self {
            value,
            selection: caret..caret,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surrogate_boundaries_and_rich_edit_paragraphs() {
        for (rich, start, expected) in [(true, 3, "𐐀\nnewã"), (false, 4, "𐐀\r\nnewã")] {
            let units: Vec<_> = "𐐀\r\noldã".encode_utf16().collect();
            assert!(Snapshot::native(units.clone(), 1, 1, rich).is_err());
            assert!(Snapshot::native(units.clone(), start, start - 1, rich).is_err());
            let snap = Snapshot::native(units, start, start + 3, rich).unwrap();
            assert_eq!(
                snap.capture(7, 42, 9, 13, vec![5], false).adjacent(),
                (Some('\n'), Some('ã'))
            );
            let updated = snap.replace("new").unwrap();
            assert_eq!(updated.value, expected);
            assert_eq!(&updated.value[updated.selection.end..], "ã");
            assert!(updated.selection.is_empty());
        }
    }

    #[test]
    fn press_must_match_the_window_thread_and_focused_child() {
        use crate::context::{Focus, Press, Surface};
        let field = Snapshot::uia("abc".into(), "a", "b", "c").unwrap().capture(
            7,
            41,
            9,
            42,
            vec![1],
            false,
        );
        let press = Press {
            window_id: 41,
            pid: 7,
            thread: 9,
            surface: Surface::App,
            focus: Focus::Caret(42),
        };
        assert!(field.matches_press(press));
        for other in [
            Press { pid: 8, ..press },
            Press {
                window_id: 99,
                ..press
            },
            Press {
                thread: 10,
                ..press
            },
            Press {
                focus: Focus::Control(43),
                ..press
            },
            Press {
                focus: Focus::Idle,
                ..press
            },
        ] {
            assert!(!field.matches_press(other));
        }
    }

    #[test]
    fn web_textarea_replaces_only_the_selected_unicode_and_line_breaks() {
        for (value, exposed_break, expected) in [
            ("a\r\n旧\r\n𐐀!", "\n", "a\r\nnew!"),
            ("a\n旧\n𐐀!", "\r\n", "a\nnew!"),
        ] {
            let snap = Snapshot::uia(
                value.into(),
                &format!("a{exposed_break}"),
                &format!("旧{exposed_break}𐐀"),
                "!",
            )
            .unwrap();
            let edited = snap.replace("new").unwrap();
            assert_eq!(edited.value, expected);
            assert_eq!(&edited.value[edited.selection.end..], "!");
        }
        assert!(Snapshot::uia("a\r\nb".into(), "a\r", "", "\nb").is_err());
        assert!(Snapshot::uia("a\u{fffc}".into(), "a", "", "\u{fffc}").is_err());
        assert!(Snapshot::uia("a\n\nb".into(), "a\r\n", "", "b").is_err());
    }

    #[test]
    fn stale_text_and_moved_caret_in_identical_surroundings_are_distinct() {
        let capture = |value: &str, before: &str, after: &str| {
            Snapshot::uia(value.into(), before, "", after)
                .unwrap()
                .capture(1, 2, 3, 4, vec![9], false)
        };
        let first = capture("aaaa", "a", "aaa");
        assert_ne!(first, capture("aaaa", "aa", "aa"));
        assert_ne!(first, capture("aaab", "a", "aab"));
        assert!(!format!("{first:?}").contains("'a'"));
        assert!(Snapshot::uia("abc".into(), "a", "z", "c").is_err());
        assert!(Snapshot::uia("abc".into(), "a", "", "c").is_err());
    }
}
