//! Whole-utterance desktop questions. Recognition never reads system state.
use super::grammar::{request, spoken};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Question {
    Time,
    Date,
    Day,
    DateTime,
    Zone,
    Battery,
    System,
}

pub(crate) fn local_question(text: &str) -> bool {
    parse(text).is_some()
}

pub(crate) fn battery_level() -> Option<u8> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        native::battery()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

pub(crate) fn local_answer(text: &str) -> Option<String> {
    use Question::*;
    let question = parse(text)?;
    // An unavailable reading is still a local answer, never a planner request.
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Some(match question {
            System => std::env::consts::OS.into(),
            _ => "This system reading is only available on macOS and Windows.".into(),
        })
    }
    #[cfg(any(windows, target_os = "macos"))]
    Some(match question {
        Battery => battery_level()
            .map(|percent| format!("Battery: {percent}%."))
            .unwrap_or_else(|| "No battery level is available on this computer.".into()),
        System => native::system(),
        Zone => native::zone().unwrap_or_else(|| "I couldn’t read the local time zone.".into()),
        Time | Date | Day | DateTime => native::clock()
            .map(|clock| clock.answer(question))
            .unwrap_or_else(|| "I couldn’t read the local clock.".into()),
    })
}

fn parse(text: &str) -> Option<Question> {
    use Question::*;
    let text = spoken(request(text));
    if text.len() > 96 {
        return None;
    }
    let mut normalized;
    let text = if text.contains(['\'', '’']) || text.bytes().any(|b| b.is_ascii_uppercase()) {
        normalized = text.to_ascii_lowercase();
        normalized.retain(|ch| !matches!(ch, '\'' | '’'));
        normalized.as_str()
    } else {
        text
    };
    let text = text.strip_suffix(" right now").unwrap_or(text);
    let subject = ["what is ", "whats ", "tell me ", "show me ", "check "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix));
    if let Some(subject) = subject {
        match subject.strip_prefix("the ").unwrap_or(subject) {
            "time" | "time now" | "current time" | "local time" | "current local time"
            | "my local time" | "what time it is" => return Some(Time),
            "date" | "todays date" | "date today" | "current date" => return Some(Date),
            "day today" | "day of the week" | "day of the week today" | "what day it is" => {
                return Some(Day)
            }
            "date and time" | "time and date" | "current date and time" => return Some(DateTime),
            "my time zone"
            | "my timezone"
            | "local time zone"
            | "local timezone"
            | "current time zone"
            | "current timezone"
            | "my current time zone"
            | "my current timezone" => return Some(Zone),
            "my battery"
            | "battery level"
            | "battery percentage"
            | "battery status"
            | "my battery level"
            | "my battery percentage"
            | "my battery status" => return Some(Battery),
            "my operating system"
            | "my os"
            | "my os version"
            | "my operating system version"
            | "operating system version"
            | "os version" => return Some(System),
            "my macos version" | "my mac os version" if cfg!(target_os = "macos") => {
                return Some(System)
            }
            "my windows version" if cfg!(windows) => return Some(System),
            _ => {}
        }
    }
    match text {
        "what time is it"
        | "what time is it now"
        | "what time is it here"
        | "whats the time here"
        | "what is the time here"
        | "what time is it locally" => Some(Time),
        "what date is it"
        | "what date is it today"
        | "what date is today"
        | "what is today"
        | "whats today" => Some(Date),
        "what day is it"
        | "what day is today"
        | "what day is it today"
        | "what day of the week is it"
        | "what day of the week is today"
        | "what day of the week is it today" => Some(Day),
        "what time zone am i in"
        | "what timezone am i in"
        | "which time zone am i in"
        | "which timezone am i in"
        | "what time zone are we in"
        | "what timezone are we in" => Some(Zone),
        "how much battery do i have"
        | "how much battery do i have left"
        | "how much battery is left"
        | "how much battery is remaining"
        | "how much battery life do i have left"
        | "whats my battery at"
        | "what is my battery at" => Some(Battery),
        "what operating system am i running"
        | "what operating system am i using"
        | "what operating system do i have"
        | "what os am i running"
        | "what os am i using"
        | "what os am i on"
        | "what os version am i running" => Some(System),
        _ => {
            let os = text.strip_prefix("what version of ")?;
            let name = [" am i running", " am i on", " do i have", " am i using"]
                .iter()
                .find_map(|suffix| os.strip_suffix(suffix))?;
            match name {
                "mac os" | "macos" if cfg!(target_os = "macos") => Some(System),
                "windows" if cfg!(windows) => Some(System),
                _ => None,
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos", test))]
struct Clock {
    year: u16,
    month: u16,
    day: u16,
    weekday: u16, // Sunday = 0 on both platforms.
    hour: u16,
    minute: u16,
}

#[cfg(any(windows, target_os = "macos", test))]
impl Clock {
    fn answer(&self, question: Question) -> String {
        const DAYS: [&str; 7] = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        let weekday = DAYS[self.weekday as usize];
        let date = || {
            let month = MONTHS[self.month as usize - 1];
            format!("{weekday}, {month} {}, {}", self.day, self.year)
        };
        let time = || {
            let hour = (self.hour + 11) % 12 + 1;
            let period = if self.hour < 12 { "AM" } else { "PM" };
            format!("{hour}:{:02} {period}", self.minute)
        };
        match question {
            Question::Time => time(),
            Question::Date => date(),
            Question::Day => weekday.into(),
            Question::DateTime => format!("{} · {}", date(), time()),
            _ => unreachable!(),
        }
    }
}

#[cfg(any(windows, target_os = "macos", test))]
fn zone_label(name: &str, minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.unsigned_abs();
    format!("{name} (UTC{sign}{:02}:{:02})", minutes / 60, minutes % 60)
}

#[cfg(target_os = "macos")]
mod native {
    use super::{zone_label, Clock};
    pub(super) use crate::platform::macos::battery;
    use std::ffi::CStr;

    fn local() -> Option<libc::tm> {
        let mut time = std::mem::MaybeUninit::uninit();
        // SAFETY: localtime_r writes a complete tm on success into our own storage.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            if libc::localtime_r(&now, time.as_mut_ptr()).is_null() {
                return None;
            }
            Some(time.assume_init())
        }
    }

    pub(super) fn clock() -> Option<Clock> {
        let t = local()?;
        Some(Clock {
            year: (t.tm_year + 1900) as u16,
            month: (t.tm_mon + 1) as u16,
            day: t.tm_mday as u16,
            weekday: t.tm_wday as u16,
            hour: t.tm_hour as u16,
            minute: t.tm_min as u16,
        })
    }

    pub(super) fn zone() -> Option<String> {
        let t = local()?;
        if t.tm_zone.is_null() {
            return None;
        }
        // SAFETY: Darwin's localtime_r supplies a NUL-terminated zone abbreviation.
        let name = unsafe { CStr::from_ptr(t.tm_zone) }.to_str().ok()?;
        Some(zone_label(name, (t.tm_gmtoff / 60) as i32))
    }

    pub(super) fn system() -> String {
        let mut version = [0u8; 64];
        let mut len = version.len();
        // SAFETY: pass the actual buffer size and no replacement value (read only).
        let status = unsafe {
            libc::sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                version.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if status == 0 {
            if let Ok(value) = CStr::from_bytes_until_nul(&version) {
                return format!("macOS {}", value.to_string_lossy());
            }
        }
        "macOS (version unavailable)".into()
    }
}

#[cfg(windows)]
mod native {
    use super::{zone_label, Clock};
    pub(super) use crate::platform::system::windows_version as system;
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

    pub(super) fn clock() -> Option<Clock> {
        let mut t = SYSTEMTIME::default();
        // SAFETY: GetLocalTime always initializes its caller-owned output.
        unsafe { GetLocalTime(&mut t) };
        Some(Clock {
            year: t.wYear,
            month: t.wMonth,
            day: t.wDay,
            weekday: t.wDayOfWeek,
            hour: t.wHour,
            minute: t.wMinute,
        })
    }

    pub(super) fn zone() -> Option<String> {
        let mut t = TIME_ZONE_INFORMATION::default();
        // SAFETY: the output struct lives through the call; reject invalid status.
        let (name, bias) = match unsafe { GetTimeZoneInformation(&mut t) } {
            0 => (&t.StandardName, 0), // No daylight-saving transitions.
            1 => (&t.StandardName, t.StandardBias),
            2 => (&t.DaylightName, t.DaylightBias),
            _ => return None,
        };
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let name = String::from_utf16_lossy(&name[..len]);
        Some(zone_label(&name, -(t.Bias + bias)))
    }

    pub(super) fn battery() -> Option<u8> {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: caller owns the output. 128 means no system battery; 255 means unknown.
        let ok = unsafe { GetSystemPowerStatus(&mut status) };
        (ok != 0 && status.BatteryFlag & 128 == 0 && status.BatteryLifePercent <= 100)
            .then_some(status.BatteryLifePercent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_complete_spoken_questions() {
        for (input, expected) in [
            ("What time is it right now?", Question::Time),
            ("Could you please tell me the time?", Question::Time),
            ("What's today’s date?", Question::Date),
            ("What day of the week is it, please?", Question::Day),
            ("What’s the date and time?", Question::DateTime),
            ("What time zone am I in?", Question::Zone),
            ("How much battery do I have left?", Question::Battery),
            ("What operating system am I running?", Question::System),
        ] {
            assert_eq!(parse(input), Some(expected), "{input}");
        }
    }

    #[test]
    fn leaves_payloads_remote_facts_and_compound_requests_alone() {
        for input in [
            "dictate what time is it?",
            "Paste the current time",
            "What time is it in Tokyo?",
            "What day is the meeting?",
            "What is my phone battery level?",
            "How much battery do I need?",
            "What version of Chrome am I running?",
            "What is the date and open Calendar",
            "time",
            "date",
            "I asked what day it is",
        ] {
            assert_eq!(local_answer(input), None, "{input}");
        }
    }

    #[test]
    fn midnight_noon_leap_day_and_fractional_offsets() {
        let mut clock = Clock {
            year: 2024,
            month: 2,
            day: 29,
            weekday: 4,
            hour: 0,
            minute: 5,
        };
        assert_eq!(
            clock.answer(Question::DateTime),
            "Thursday, February 29, 2024 · 12:05 AM"
        );
        clock.hour = 12;
        assert_eq!(clock.answer(Question::Time), "12:05 PM");
        clock.hour = 23;
        assert_eq!(clock.answer(Question::Time), "11:05 PM");
        assert_eq!(zone_label("NST", -210), "NST (UTC-03:30)");
        assert_eq!(zone_label("NPT", 345), "NPT (UTC+05:45)");
    }
}
