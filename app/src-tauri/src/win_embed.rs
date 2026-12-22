//! Windows only: keep mpv's embedded video window *below* the WebView so the transparent UI overlay
//! stays on top, and disable it so it can never take mouse or keyboard focus away from the UI (mpv runs
//! with `--input-vo-keyboard=no`, so keys sent to its window would simply be lost).

use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, SetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};

unsafe extern "system" fn tame_mpv(hwnd: HWND, found: LPARAM) -> BOOL {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "mpv" {
        SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        // A disabled window gets no mouse or keyboard input and can't hold focus; it still draws video.
        EnableWindow(hwnd, 0);
        *(found as *mut bool) = true;
    }
    1
}

/// mpv creates (or re-creates) its child window asynchronously; poll briefly until it exists.
pub fn keep_video_below(parent: i64) {
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let mut found = false;
            unsafe {
                EnumChildWindows(parent as isize as HWND, Some(tame_mpv), &mut found as *mut bool as LPARAM);
            }
            if found {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}
