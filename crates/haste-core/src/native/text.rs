use super::Field;
use crate::error::{Error, Result};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub(super) const LIMIT: usize = 1024 * 1024;

pub(super) fn invalid_selection() -> Error {
    Error::new("The editor did not expose one exact selection. Place the caret in a plain text field and try again")
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub value: String,
    pub selection: Range<usize>,
}

impl Snapshot {
    /// EDIT positions count UTF-16 units, not bytes. RichEdit counts a paragraph
    /// break as one unit even when WM_GETTEXT expands it to CRLF.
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
    pub fn uia(value: String, before: &str, selected: &str, after: &str) -> Result<Self> {
        let start = before.len();
        let end = start + selected.len();
        if value
            .strip_prefix(before)
            .and_then(|rest| rest.strip_prefix(selected))
            != Some(after)
        {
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
            selection: self.selection.clone(),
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
            return Err(Error::new("The field is too large to verify safely"));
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
