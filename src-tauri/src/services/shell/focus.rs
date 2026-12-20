//! Keyboard focus hand-back. The dock never takes focus on a click; it only becomes focusable
//! while a text field (or keyboard navigation) needs the keyboard. When it flips to focusable we
//! remember the window the user was in; when it lets go and is still the foreground window, that
//! window gets the foreground back (or, if it is gone, hidden or minimized, the next normal window
//! in Z order). A window the user has clicked since is never touched.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SetForegroundWindow, GWL_EXSTYLE, GW_HWNDNEXT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::{watch, window};

/// The foreground window (raw HWND) from before the dock took focus; 0 = none.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

fn is_own(h: HWND) -> bool {
    if h.is_invalid() {
        return false;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid as *mut u32));
    }
    pid == std::process::id()
}

/// Brings the dock window `raw` to the foreground for the keyboard (main thread). Not the
/// toolkit's set_focus: when Windows refuses, that one taps a synthetic Alt key, and right after
/// the dock's own Start took the Windows key, Windows' Start then opened as well. Here, when
/// refused, this thread borrows the foreground thread's input state for a moment instead.
pub(super) fn bring_to_front(raw: isize) {
    let h = hwnd(raw);
    unsafe {
        if GetForegroundWindow() == h {
            return;
        }
        if SetForegroundWindow(h).as_bool() {
            return;
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(h);
        let ok = SetForegroundWindow(h).as_bool();
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        if ok {
            tracing::info!(from = %watch::describe_window(fg.0 as isize), "dock brought to the front for the keyboard (input attached)");
        } else {
            tracing::warn!(front = %watch::describe_window(fg.0 as isize), "dock could not take the foreground: typing goes to the window in front");
        }
    }
}

/// True while one of GlintBar's own windows is the foreground window.
pub(super) fn foreground_is_own() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    is_own(fg)
}

/// Exists, is shown, is not minimized or cloaked, and is not ours.
fn usable(h: HWND) -> bool {
    if h.is_invalid() || is_own(h) {
        return false;
    }
    let ok = unsafe { IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() };
    ok && !watch::is_cloaked(h)
}

/// The dock is about to become focusable: remember who has the foreground (unless it is us).
pub(super) fn remember_foreground() {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || is_own(fg) {
        return;
    }
    PREVIOUS.store(fg.0 as isize, Ordering::SeqCst);
    tracing::info!(previous = %watch::describe_window(fg.0 as isize), "dock takes keyboard focus");
}

/// The dock stopped being focusable. Main thread.
/// How long a window the dock just started may take to come forward before the dock gives up
/// waiting and hands the foreground back.
const NEW_WINDOW_WAIT: Duration = Duration::from_secs(4);
/// Set when the dock starts an app: until then (or until that app is in front) no hand-back.
static EXPECTING_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// The dock started an app (from Start, a pin, a search result). Its window is about to come
/// forward, so the foreground must not go back to the window the user was in before: with a
/// full-screen game there, Start's choice opened and the game came straight back over it.
pub(super) fn expect_new_foreground() {
    *EXPECTING_UNTIL.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now() + NEW_WINDOW_WAIT);
}

/// Hold the hand-back off: an app was just started, its time is not up, and the dock is still
/// the window in front (nothing else has come forward yet).
fn keep_waiting(expecting_until: Option<Instant>, now: Instant, dock_in_front: bool) -> bool {
    dock_in_front && expecting_until.map(|until| now < until).unwrap_or(false)
}

pub(super) fn schedule_hand_back() {
    tauri::async_runtime::spawn(async {
        // The launch asked for in the same click is on its way through IPC: let it announce itself.
        tokio::time::sleep(Duration::from_millis(60)).await;
        loop {
            let until = *EXPECTING_UNTIL.lock().unwrap_or_else(|p| p.into_inner());
            if !keep_waiting(until, Instant::now(), foreground_is_own()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        *EXPECTING_UNTIL.lock().unwrap_or_else(|p| p.into_inner()) = None;
        // Leaves a window that came forward alone; otherwise back to where the user was.
        window::on_main(hand_back);
    });
}

/// The next window below `start` in Z order that a user could be working in.
fn next_in_z_order(start: HWND) -> Option<HWND> {
    let mut cur = start;
    for _ in 0..512 {
        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(h) if !h.is_invalid() => h,
            _ => return None,
        };
        if !usable(cur) {
            continue;
        }
        let ex = unsafe { GetWindowLongW(cur, GWL_EXSTYLE) } as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 {
            continue;
        }
        return Some(cur);
    }
    None
}

fn hand_back() {
    let prev = PREVIOUS.swap(0, Ordering::SeqCst);
    let fg = unsafe { GetForegroundWindow() };
    if !is_own(fg) {
        // The user went somewhere else themselves (or nothing is in front): leave it alone.
        tracing::info!(front = %watch::describe_window(fg.0 as isize), "focus released; another window is already in front");
        return;
    }
    if prev != 0 {
        let p = hwnd(prev);
        if usable(p) {
            let ok = unsafe { SetForegroundWindow(p) }.as_bool();
            if ok {
                tracing::info!(to = %watch::describe_window(prev), "focus handed back to the previous window");
                return;
            }
            tracing::warn!(to = %watch::describe_window(prev), "focus not handed back: SetForegroundWindow refused");
        } else {
            tracing::info!("the previous window is gone, hidden or minimized; activating the next window instead");
        }
    }
    match next_in_z_order(fg) {
        Some(next) => {
            let ok = unsafe { SetForegroundWindow(next) }.as_bool();
            tracing::info!(to = %watch::describe_window(next.0 as isize), ok, "focus handed to the next window in Z order");
        }
        None => tracing::info!("focus released; no other window to activate"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_hand_back_while_a_started_app_is_on_its_way() {
        let now = Instant::now();
        let soon = Some(now + Duration::from_secs(2));
        // Just started, nothing in front of the dock yet: wait.
        assert!(keep_waiting(soon, now, true));
        // Its window (or any other) came forward: nothing to wait for.
        assert!(!keep_waiting(soon, now, false));
        // It never showed up: time is up, the user goes back to where they were.
        assert!(!keep_waiting(Some(now), now + Duration::from_millis(1), true));
        // Nothing was started (Esc, a click elsewhere): hand back at once.
        assert!(!keep_waiting(None, now, true));
    }
}
