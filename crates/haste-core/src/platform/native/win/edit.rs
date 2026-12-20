//! Standard EDIT and RichEdit accept a selection replacement directly. All
//! messages used here are system-marshalled (< WM_USER); never pass a remote
//! pointer to a private RichEdit message or assume a custom widget is EDIT.
use super::{protected, stale, uncertain};
use crate::error::{Error, Result};
use crate::platform::native::text::{invalid_selection, Snapshot, LIMIT};
use std::borrow::Cow;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_GETLIMITTEXT, EM_GETPASSWORDCHAR, EM_GETSEL, EM_REPLACESEL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowLongW, IsWindowUnicode, SendMessageTimeoutW, ES_MULTILINE, ES_PASSWORD,
    ES_READONLY, GWL_STYLE, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, WM_GETTEXT,
    WM_GETTEXTLENGTH,
};

#[derive(Clone, Copy)]
pub(super) struct Edit {
    hwnd: HWND,
    rich: bool,
}

impl Edit {
    pub fn from_handle(hwnd: HWND) -> Option<Self> {
        let mut name = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
        let class = String::from_utf16(&name[..n]).ok()?;
        let rich = [
            "RichEdit20W",
            "RichEdit50W",
            "RichEdit60W",
            "RichEditD2D",
            "RichEditD2DPT",
        ]
        .iter()
        .any(|c| class.eq_ignore_ascii_case(c));
        (rich || class.eq_ignore_ascii_case("Edit")).then_some(Self { hwnd, rich })
    }

    fn send(&self, message: u32, w: usize, l: isize) -> Result<usize> {
        let mut answer = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                self.hwnd,
                message,
                WPARAM(w),
                LPARAM(l),
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                300,
                Some(&mut answer),
            )
        };
        if ok.0 == 0 {
            return Err(Error::new(
                "The text control did not respond. Check the field before retrying",
            ));
        }
        Ok(answer)
    }

    pub fn check_password(&self) -> Result<()> {
        let style = unsafe { GetWindowLongW(self.hwnd, GWL_STYLE) };
        if style == 0 || style & ES_PASSWORD != 0 || self.send(EM_GETPASSWORDCHAR, 0, 0)? != 0 {
            return Err(protected());
        }
        Ok(())
    }

    fn writable(&self) -> Result<i32> {
        self.check_password()?;
        let style = unsafe { GetWindowLongW(self.hwnd, GWL_STYLE) };
        if style == 0
            || style & ES_READONLY != 0
            || !unsafe { IsWindowUnicode(self.hwnd) }.as_bool()
        {
            return Err(Error::new("Choose an editable Unicode text field"));
        }
        Ok(style)
    }

    pub fn read(&self) -> Result<Snapshot> {
        self.writable()?;
        let len = self.send(WM_GETTEXTLENGTH, 0, 0)?;
        if len > LIMIT {
            return Err(Error::new("The document is too large to verify safely"));
        }
        // A spare unit lets us detect growth rather than accepting truncation.
        let mut text = vec![0u16; len + 2];
        if self.send(WM_GETTEXT, text.len(), text.as_mut_ptr() as isize)? != len {
            return Err(stale());
        }
        text.truncate(len);
        let (mut start, mut end) = (u32::MAX, u32::MAX);
        let packed = self.send(
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        )?;
        if start == u32::MAX || end == u32::MAX {
            if packed as u32 == u32::MAX {
                return Err(invalid_selection());
            }
            start = packed as u32 & 0xffff;
            end = (packed as u32) >> 16;
        }
        Snapshot::native(text, start as usize, end as usize, self.rich)
    }

    pub fn replace(
        &self,
        before: &Snapshot,
        text: &str,
        recheck: impl FnOnce() -> Result<()>,
    ) -> Result<Snapshot> {
        let style = self.writable()?;
        let replacement = if text.contains(['\n', '\r']) {
            if style & ES_MULTILINE == 0 {
                return Err(Error::new("This field cannot accept line breaks"));
            }
            let lines = text.replace("\r\n", "\n").replace('\r', "\n");
            Cow::Owned(if self.rich {
                lines
            } else {
                lines.replace('\n', "\r\n")
            })
        } else {
            Cow::Borrowed(text)
        };
        let expected = before.replace(&replacement)?;
        let limit = self.send(EM_GETLIMITTEXT, 0, 0)?;
        if limit == 0 || expected.value.encode_utf16().count() > limit {
            return Err(Error::new(
                "The insertion would exceed this field's character limit",
            ));
        }
        let mut units: Vec<u16> = replacement
            .encode_utf16()
            .map(|u| if self.rich && u == 10 { 13 } else { u })
            .collect();
        units.push(0);
        recheck()?;
        // Let the editor own its undo record, formatting, selection and caret.
        self.send(EM_REPLACESEL, 1, units.as_ptr() as isize)
            .map_err(|_| uncertain())?;
        Ok(expected)
    }
}
