//! Opt-in Windows integration check. Only the test's own child is targeted;
//! no real app is opened, activated, typed into or closed.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

fn passive_native_fixture() {
    assert_eq!(std::env::var("HASTE_UIA_FIXTURE").as_deref(), Ok("child"));
    use std::ptr::null_mut;
    use windows_sys::w;
    // A tool window without an activation path. Only the left monitor is used.
    unsafe {
        let x = wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN);
        assert!(x < -240);
        let root = wm::CreateWindowExW(
            wm::WS_EX_NOACTIVATE | wm::WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Haste test"),
            wm::WS_POPUP,
            x + 8,
            12,
            220,
            80,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!root.is_null());
        let check = wm::CreateWindowExW(
            0,
            w!("BUTTON"),
            w!("Haste fixture option"),
            wm::WS_CHILD | wm::WS_VISIBLE | wm::BS_AUTOCHECKBOX as u32,
            0,
            0,
            200,
            36,
            root,
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!check.is_null());
        let secret = wm::CreateWindowExW(
            0,
            w!("EDIT"),
            w!("private-fixture-value"),
            wm::WS_CHILD | wm::WS_VISIBLE | wm::ES_PASSWORD as u32,
            0,
            40,
            200,
            30,
            root,
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!secret.is_null());
        wm::ShowWindow(root, wm::SW_SHOWNOACTIVATE);
        println!("\nfixture={}", root as usize);
        std::io::stdout().flush().unwrap();
        wm::SetTimer(root, 1, 10000, None);
        let mut msg = std::mem::zeroed();
        while wm::GetMessageW(&mut msg, null_mut(), 0, 0) > 0 && msg.message != wm::WM_TIMER {
            wm::DispatchMessageW(&msg);
        }
        wm::DestroyWindow(root);
    }
}

#[tokio::test]
#[ignore = "uses a non-activating child window on a Windows left monitor"]
async fn background_window_receipts() {
    if std::env::var_os("HASTE_UIA_FIXTURE").is_some() {
        return passive_native_fixture();
    }
    let before = unsafe { GetForegroundWindow() };
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--nocapture", "background_window_receipts"])
        .env("HASTE_UIA_FIXTURE", "child")
        .creation_flags(0x08000000)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let hwnd = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(std::io::Result::ok)
        .find_map(|line| line.strip_prefix("fixture=")?.parse::<u64>().ok())
        .unwrap();
    let inspect = execute(&json!({"pid":pid,"window_id":hwnd,"op":"inspect"})).await;
    let toggle =
        execute(&json!({"pid":pid,"window_id":hwnd,"op":"toggle","label":"Haste fixture option"}))
            .await;
    let after = unsafe { GetForegroundWindow() };
    let _ = child.kill();
    child.wait().unwrap();
    assert_eq!(before, after);
    let visible = inspect.unwrap();
    assert!(visible.contains("Haste fixture option") && !visible.contains("private-fixture-value"));
    assert_eq!(
        serde_json::from_str::<Value>(&toggle.unwrap()).unwrap()["completed"],
        1
    );
    assert!(verify_window(pid, hwnd).is_err());
}
