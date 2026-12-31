//! Run on an idle, unlocked desktop. HASTE_FOCUS_ROUNDS=1000 for the release gate:
//! cargo test -p haste-core --lib background_window_receipts -- --ignored --nocapture
//! Only the child is targeted. Any concurrent input makes the run inconclusive.
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

mod focus;

fn passive_native_fixture() {
    assert_eq!(std::env::var("HASTE_UIA_FIXTURE").as_deref(), Ok("child"));
    let _physical = crate::platform::workspace::Physical::enter().unwrap();
    use std::ptr::null_mut;
    use windows_sys::w;
    // A layered, click-through window. Prefer a left display when available,
    // but don't require one or assume that all monitors have the same top edge.
    unsafe {
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
        let mut x = wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN) + 8;
        let rect = windows_sys::Win32::Foundation::RECT {
            left: x,
            top: 12,
            right: x + 220,
            bottom: 192,
        };
        if MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null() {
            x = 8;
        }
        let owner = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        let guard = focus::FixtureGuard::install(owner);
        let root = wm::CreateWindowExW(
            wm::WS_EX_NOACTIVATE | wm::WS_EX_TOOLWINDOW | wm::WS_EX_LAYERED | wm::WS_EX_TRANSPARENT,
            w!("STATIC"),
            w!("Haste test"),
            wm::WS_POPUP,
            x,
            12,
            220,
            180,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!root.is_null());
        assert_ne!(wm::SetLayeredWindowAttributes(root, 0, 1, wm::LWA_ALPHA), 0);
        let control = |id: usize, class, text, style, y| {
            let handle = wm::CreateWindowExW(
                0,
                class,
                text,
                wm::WS_CHILD | wm::WS_VISIBLE | style,
                0,
                y,
                200,
                28,
                root,
                id as wm::HMENU,
                null_mut(),
                null_mut(),
            );
            assert!(!handle.is_null());
            handle
        };
        let check = control(
            1,
            w!("BUTTON"),
            w!("Haste fixture option"),
            wm::BS_AUTOCHECKBOX as u32,
            0,
        );
        control(
            2,
            w!("EDIT"),
            w!("private-fixture-value"),
            wm::ES_PASSWORD as u32,
            30,
        );
        control(3, w!("STATIC"), w!("Fixture text"), 0, 60);
        control(4, w!("EDIT"), w!(""), wm::WS_TABSTOP, 90);
        control(
            5,
            w!("BUTTON"),
            w!("Test action"),
            wm::BS_PUSHBUTTON as u32,
            120,
        );
        control(
            6,
            w!("BUTTON"),
            w!("Test choice"),
            wm::BS_AUTORADIOBUTTON as u32,
            150,
        );
        wm::ShowWindow(root, wm::SW_SHOWNOACTIVATE);
        println!("\nfixture={}", root as usize);
        std::io::stdout().flush().unwrap();
        // EOF also closes the fixture if the parent panics or is terminated.
        thread::spawn(move || {
            let _ = std::io::stdin().read(&mut [0]);
            wm::PostThreadMessageW(owner, wm::WM_QUIT, 0, 0);
        });
        assert_ne!(wm::SetTimer(root, 1, 120_000, None), 0);
        let mut msg = wm::MSG::default();
        while wm::GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            assert_ne!(msg.message, wm::WM_TIMER, "fixture timed out");
            assert!(!(wm::WM_KEYFIRST..=wm::WM_KEYLAST).contains(&msg.message));
            wm::DispatchMessageW(&msg);
        }
        guard.assert_passive();
        assert_eq!(wm::SendMessageW(check, wm::BM_GETCHECK, 0, 0), 0);
        wm::ShowWindow(root, wm::SW_HIDE);
        wm::DestroyWindow(root);
    }
}

fn report(operation: &str, times: &mut [Duration]) {
    times.sort_unstable();
    let n = times.len();
    println!(
        "{operation}: n={n} p50={:?} p95={:?}",
        times[n.div_ceil(2) - 1],
        times[(95 * n).div_ceil(100) - 1]
    );
}

// This fixture deliberately passes hit tests through to the user's desktop.
// Bind the exact child HWND instead of calling ElementFromPoint on another app.
fn fixture_points(pid: u32, id: u64) {
    use crate::platform::workspace::Physical;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let _physical = Physical::enter().unwrap();
    let mut settings = Settings::default();
    let window = Window::open(pid, id, &settings).unwrap();
    settings
        .excluded_apps
        .push(crate::context::process_name_for_pid(pid).unwrap());
    assert!(Window::open(pid, id, &settings).is_err());
    apartment(|uia| unsafe {
        let mut frame = RECT::default();
        GetWindowRect(window.hwnd, &mut frame).unwrap();
        for (id, role) in [(1, Some("checkbox")), (2, None), (4, Some("text field"))] {
            let handle = HWND(wm::GetDlgItem(window.hwnd.0, id));
            assert!(window.contains(handle));
            let mut bounds = RECT::default();
            GetWindowRect(handle, &mut bounds).unwrap();
            let point = (bounds.left + 5, bounds.top + 5);
            let element = uia.ElementFromHandle(handle).unwrap();
            let hit = point::describe(uia, window, &element, point, frame);
            assert_eq!(hit.map(|(_, role)| role), role);
        }
        Ok(())
    })
    .unwrap();
}

// WinEvents are delivered to the installing thread. Stay on that thread
// while execute() does its actual UIA work in the production MTA worker.
#[tokio::test(flavor = "current_thread")]
#[ignore = "requires an idle Windows desktop; opens a non-activating test window"]
async fn background_window_receipts() {
    if std::env::var_os("HASTE_UIA_FIXTURE").is_some() {
        return passive_native_fixture();
    }
    let rounds = std::env::var("HASTE_FOCUS_ROUNDS")
        .map(|s| s.parse::<usize>().expect("invalid HASTE_FOCUS_ROUNDS"))
        .unwrap_or(1);
    assert!((1..=1000).contains(&rounds));
    let watch = focus::Watch::start();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--nocapture", "background_window_receipts"])
        .env("HASTE_UIA_FIXTURE", "child")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    // Keep stdout alive and reap the fixture even when a check panics.
    let mut fixture = Fixture(child);
    let hwnd = stdout
        .by_ref()
        .lines()
        .map_while(std::io::Result::ok)
        .find_map(|line| line.strip_prefix("fixture=")?.parse::<u64>().ok())
        .expect("child failed to create fixture");
    watch.shown(hwnd);
    thread::spawn(move || fixture_points(pid, hwnd))
        .join()
        .unwrap();
    watch.check("point", 1);
    for (op, label) in [("invoke", "Test action"), ("select", "Test choice")] {
        let result = execute(&json!({"pid":pid,"window_id":hwnd,"op":op,"label":label})).await;
        watch.check(op, 1);
        let denial = result.unwrap_err();
        assert_eq!(crate::control::code(&denial.message), "blocked", "{denial}");
    }
    let inspect = json!({"pid":pid,"window_id":hwnd,"op":"inspect"});
    let toggle = json!({"pid":pid,"window_id":hwnd,"op":"toggle","label":"Haste fixture option"});
    let edits = ["first", "second"].map(|value| {
        json!({"pid":pid,"window_id":hwnd,"op":"set_value","label":"Fixture text","value":value})
    });
    let mut reads = Vec::with_capacity(rounds);
    let mut denials = Vec::with_capacity(rounds);
    let mut writes = Vec::with_capacity(rounds);
    for round in 1..=rounds {
        let start = Instant::now();
        let result = execute(&inspect).await;
        reads.push(start.elapsed());
        watch.check("inspect", round);
        let visible = result.unwrap();
        assert!(
            visible.contains("Haste fixture option") && !visible.contains("private-fixture-value")
        );

        let start = Instant::now();
        let result = execute(&toggle).await;
        denials.push(start.elapsed());
        watch.check("toggle", round);
        let denial = result.unwrap_err();
        assert_eq!(crate::control::code(&denial.message), "blocked", "{denial}");

        let start = Instant::now();
        let result = execute(&edits[round % 2]).await;
        writes.push(start.elapsed());
        watch.check("set_value", round);
        assert_eq!(
            serde_json::from_str::<Value>(&result.unwrap()).unwrap()["completed"],
            1
        );
    }
    fixture.finish();
    watch.hidden();
    assert!(verify_window(pid, hwnd).is_err());
    report("inspect", &mut reads);
    report("toggle (blocked)", &mut denials);
    report("set_value", &mut writes);
    println!("No foreground or focus events; keyboard target and sampled pointer unchanged.");
}

struct Fixture(std::process::Child);

impl Fixture {
    fn finish(&mut self) {
        // Child::wait closes the pipe to signal shutdown before it waits.
        assert!(self.0.wait().unwrap().success());
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.wait();
    }
}
