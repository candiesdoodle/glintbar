//! Notification-area icons, read from the taskbar's own toolbar windows (Explorer keeps each
//! icon's owner window, id and callback message in the toolbar button data). Clicks are
//! forwarded as the taskbar would send them.
//!
//! This works where the classic toolbar exists: Windows 10 and Windows 11 before the XAML
//! tray (22H2). There `list` reports `supported: false` and the UI offers Windows' own
//! overflow flyout instead. Windows places that flyout by its own (hidden) taskbar, so it is
//! moved next to the dock tile that opened it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, PAGE_READWRITE};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ,
};
use windows::Win32::UI::Controls::{TBBUTTON, TBSTATE_HIDDEN, TB_BUTTONCOUNT, TB_GETBUTTON, TB_GETBUTTONTEXTW};
use windows::core::BOOL;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetWindowRect, GetWindowThreadProcessId,
    GetForegroundWindow, IsWindow, IsWindowVisible, PostMessageW, SendMessageTimeoutW, SetWindowPos, HICON, SMTO_ABORTIFHUNG, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

use tauri::{AppHandle, Manager};

use crate::error::{SvcError, SvcResult};

/// Explorer's per-button data (undocumented but stable since Windows XP).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TrayData {
    hwnd: isize,
    uid: u32,
    callback: u32,
    reserved: [u32; 2],
    hicon: isize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrayIcon {
    /// "<hwnd>:<uid>"
    pub key: String,
    pub hwnd: i64,
    pub uid: u32,
    pub callback: u32,
    pub tooltip: String,
    /// PNG data URL.
    pub icon: Option<String>,
    /// In the overflow ("hidden icons") area rather than next to the clock.
    pub overflow: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrayList {
    pub supported: bool,
    pub reason: Option<String>,
    pub icons: Vec<TrayIcon>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickArgs {
    pub hwnd: i64,
    pub uid: u32,
    pub callback: u32,
    /// "left", "right" or "double"
    pub button: String,
}

/// hicon value -> data URL (icons rarely change; the handle changes when they do).
static ICONS: Mutex<Option<HashMap<isize, Option<String>>>> = Mutex::new(None);

fn icon_for(hicon: isize) -> Option<String> {
    {
        let g = ICONS.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(found) = g.as_ref().and_then(|m| m.get(&hicon)) {
            return found.clone();
        }
    }
    let url = super::icon::to_data_url(HICON(hicon as *mut c_void));
    let mut g = ICONS.lock().unwrap_or_else(|p| p.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if map.len() > 200 {
        map.clear();
    }
    map.insert(hicon, url.clone());
    url
}

fn toolbars() -> Vec<(HWND, bool)> {
    let mut out = Vec::new();
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            if let Ok(notify) = FindWindowExW(Some(tray), None, w!("TrayNotifyWnd"), PCWSTR::null()) {
                if let Ok(pager) = FindWindowExW(Some(notify), None, w!("SysPager"), PCWSTR::null()) {
                    if let Ok(tb) = FindWindowExW(Some(pager), None, w!("ToolbarWindow32"), PCWSTR::null()) {
                        out.push((tb, false));
                    }
                }
            }
        }
        if let Ok(overflow) = FindWindowW(w!("NotifyIconOverflowWindow"), PCWSTR::null()) {
            if let Ok(tb) = FindWindowExW(Some(overflow), None, w!("ToolbarWindow32"), PCWSTR::null()) {
                out.push((tb, true));
            }
        }
    }
    out
}

fn send(tb: HWND, msg: u32, wparam: usize, lparam: isize) -> Option<usize> {
    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(tb, msg, WPARAM(wparam), LPARAM(lparam), SMTO_ABORTIFHUNG, 500, Some(&mut result as *mut usize))
    };
    if ok.0 == 0 {
        None
    } else {
        Some(result)
    }
}

fn read_toolbar(tb: HWND, overflow: bool, out: &mut Vec<TrayIcon>) -> SvcResult<()> {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(tb, Some(&mut pid as *mut u32)) };
    if pid == 0 {
        return Ok(());
    }
    let access = PROCESS_ACCESS_RIGHTS(PROCESS_VM_OPERATION.0 | PROCESS_VM_READ.0 | PROCESS_QUERY_LIMITED_INFORMATION.0);
    let process = unsafe { OpenProcess(access, false, pid) }.map_err(|_| SvcError::Denied("taskbar access was refused".into()))?;
    let count = send(tb, TB_BUTTONCOUNT, 0, 0).unwrap_or(0).min(256);
    let remote = unsafe { VirtualAllocEx(process, None, 4096, MEM_COMMIT, PAGE_READWRITE) };
    if remote.is_null() {
        unsafe {
            let _ = CloseHandle(process);
        }
        return Err(SvcError::Denied("taskbar access was refused".into()));
    }
    for i in 0..count {
        if send(tb, TB_GETBUTTON, i, remote as isize).unwrap_or(0) == 0 {
            continue;
        }
        let mut button = TBBUTTON::default();
        let read = unsafe {
            ReadProcessMemory(process, remote, &mut button as *mut TBBUTTON as *mut c_void, std::mem::size_of::<TBBUTTON>(), None)
        };
        if read.is_err() || (button.fsState as u32 & TBSTATE_HIDDEN) != 0 || button.dwData == 0 {
            continue;
        }
        let mut data = TrayData::default();
        let read = unsafe {
            ReadProcessMemory(
                process,
                button.dwData as *const c_void,
                &mut data as *mut TrayData as *mut c_void,
                std::mem::size_of::<TrayData>(),
                None,
            )
        };
        if read.is_err() || data.hwnd == 0 {
            continue;
        }
        let mut tooltip = String::new();
        // Ask for the length first (lParam 0): the toolbar writes the whole text with no size
        // limit, so only let it write into our 4 KB remote page when the text fits.
        let probe = send(tb, TB_GETBUTTONTEXTW, button.idCommand as usize, 0).unwrap_or(usize::MAX);
        let fits = probe != usize::MAX && probe > 0 && probe < 2000;
        let fetched = if fits { send(tb, TB_GETBUTTONTEXTW, button.idCommand as usize, remote as isize) } else { None };
        if let Some(len) = fetched {
            // -1 (no text) arrives as usize::MAX.
            let len = if len == usize::MAX { 0 } else { len.min(probe) };
            if len > 0 {
                let mut text = vec![0u16; len];
                let ok = unsafe {
                    ReadProcessMemory(process, remote, text.as_mut_ptr() as *mut c_void, len * 2, None)
                };
                if ok.is_ok() {
                    tooltip = super::util::from_wide(&text).trim().to_string();
                }
            }
        }
        out.push(TrayIcon {
            key: format!("{}:{}", data.hwnd, data.uid),
            hwnd: data.hwnd as i64,
            uid: data.uid,
            callback: data.callback,
            tooltip,
            icon: icon_for(data.hicon),
            overflow,
        });
    }
    unsafe {
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        let _ = CloseHandle(process);
    }
    Ok(())
}

pub fn list() -> SvcResult<TrayList> {
    if cfg!(target_pointer_width = "32") {
        return Ok(TrayList { supported: false, reason: Some("A 32-bit GlintBar cannot read icons from the 64-bit taskbar.".into()), icons: Vec::new() });
    }
    // Windows 11 22H2 and later draw the tray in XAML; whatever classic toolbar is left there is
    // not the real tray. Never read Explorer's memory on those builds.
    let build = super::util::windows_build();
    if build >= 22621 {
        return Ok(TrayList {
            supported: false,
            reason: Some("Tray icons can't be listed on this Windows version because it draws them itself.".into()),
            icons: Vec::new(),
        });
    }
    let bars = toolbars();
    let mut icons = Vec::new();
    for (tb, overflow) in &bars {
        let _ = read_toolbar(*tb, *overflow, &mut icons);
    }
    if icons.is_empty() && bars.is_empty() {
        return Ok(TrayList {
            supported: false,
            reason: Some("Tray icons can't be listed on this Windows version because it draws them itself.".into()),
            icons,
        });
    }
    Ok(TrayList { supported: true, reason: None, icons })
}

pub fn click(args: ClickArgs) -> SvcResult<()> {
    // Tray callbacks are private messages (WM_USER and up). Refusing system messages keeps this
    // from being used to post WM_CLOSE / WM_QUIT etc. to arbitrary windows.
    if args.callback < 0x0400 {
        return Err(SvcError::bad_args("not a tray icon message"));
    }
    let hwnd = HWND(args.hwnd as isize as *mut c_void);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err(SvcError::NotFound("that app has closed".into()));
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        // Lets the app bring its menu or window to the front.
        let _ = AllowSetForegroundWindow(pid);
    }
    // Classic (version 0) notification format: wParam = icon id, lParam = mouse message.
    let post = |msg: u32| unsafe { PostMessageW(Some(hwnd), args.callback, WPARAM(args.uid as usize), LPARAM(msg as isize)) };
    match args.button.as_str() {
        "left" => {
            post(WM_LBUTTONDOWN)?;
            post(WM_LBUTTONUP)?;
        }
        "right" => {
            post(WM_RBUTTONDOWN)?;
            post(WM_RBUTTONUP)?;
            post(WM_CONTEXTMENU)?;
        }
        "double" => {
            post(WM_LBUTTONDOWN)?;
            post(WM_LBUTTONUP)?;
            post(WM_LBUTTONDBLCLK)?;
            post(WM_LBUTTONUP)?;
        }
        _ => return Err(SvcError::bad_args("button must be left, right or double")),
    }
    Ok(())
}

/// The tile that opens the flyout: its dock window and its box in that page (CSS px).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OverflowArgs {
    pub label: Option<String>,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Where the flyout goes: the tile's box and its monitor, in physical screen pixels.
struct Placement {
    tile: (i32, i32, i32, i32),
    monitor: (i32, i32, i32, i32),
    scale: f64,
}

fn placement(app: &AppHandle, args: &OverflowArgs) -> Option<Placement> {
    let label = args.label.as_deref()?;
    if args.width <= 0.0 || args.height <= 0.0 {
        return None;
    }
    let window = app.get_webview_window(label)?;
    let origin = window.inner_position().ok()?;
    let scale = window.scale_factor().ok()?;
    let monitor = window.current_monitor().ok()??;
    let at = |v: f64| (v * scale).round() as i32;
    let tile = (
        origin.x + at(args.left),
        origin.y + at(args.top),
        origin.x + at(args.left + args.width),
        origin.y + at(args.top + args.height),
    );
    let (mp, ms) = (monitor.position(), monitor.size());
    Some(Placement { tile, monitor: (mp.x, mp.y, mp.x + ms.width as i32, mp.y + ms.height as i32), scale })
}

/// Top-left corner for a `w` x `h` flyout beside the tile, on the side away from the screen edge
/// the dock is on, kept on the tile's monitor.
fn flyout_origin(p: &Placement, w: i32, h: i32) -> (i32, i32) {
    let (tl, tt, tr, tb) = p.tile;
    let (ml, mt, mr, mb) = p.monitor;
    let gap = (8.0 * p.scale).round() as i32;
    let margin = (6.0 * p.scale).round() as i32;
    let (cx, cy) = ((tl + tr) / 2, (tt + tb) / 2);
    // The dock edge is the one nearest to the tile.
    let near = [(tt - mt, 't'), (mb - tb, 'b'), (tl - ml, 'l'), (mr - tr, 'r')];
    let edge = near.iter().min_by_key(|(d, _)| *d).map(|(_, e)| *e).unwrap_or('b');
    let (x, y) = match edge {
        't' => (cx - w / 2, tb + gap),
        'l' => (tr + gap, cy - h / 2),
        'r' => (tl - gap - w, cy - h / 2),
        _ => (cx - w / 2, tt - gap - h),
    };
    let clamp = |v: i32, lo: i32, hi: i32| if hi < lo { lo } else { v.clamp(lo, hi) };
    (clamp(x, ml + margin, mr - margin - w), clamp(y, mt + margin, mb - margin - h))
}

/// The visible overflow flyout: the XAML one on Windows 11, the classic one on Windows 10.
fn find_flyout() -> Option<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let found = unsafe { &mut *(lparam.0 as *mut isize) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return BOOL(1);
        }
        let mut buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        let class = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
        if class == "TopLevelWindowForOverflowXamlIsland" || class == "NotifyIconOverflowWindow" {
            *found = hwnd.0 as isize;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut found: isize = 0;
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut isize as isize));
    }
    (found != 0).then(|| HWND(found as *mut c_void))
}

/// When the flyout last went away, and whether a thread is watching it now.
static FLYOUT_CLOSED_AT: Mutex<Option<Instant>> = Mutex::new(None);
static FLYOUT_WATCHED: AtomicBool = AtomicBool::new(false);

/// A press on the tile closes an open flyout before the click arrives: within this long after it
/// went away, the click was that press, not a request to open it again.
const JUST_CLOSED: Duration = Duration::from_millis(500);

fn just_closed() -> bool {
    let at = *FLYOUT_CLOSED_AT.lock().unwrap_or_else(|p| p.into_inner());
    at.map(|t| t.elapsed() < JUST_CLOSED).unwrap_or(false)
}

/// Notes when the flyout closes (checked every 40 ms while it is open, at most two minutes).
fn watch_flyout() {
    if FLYOUT_WATCHED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let started = Instant::now();
        while find_flyout().is_some() && started.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(40));
        }
        *FLYOUT_CLOSED_AT.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
        FLYOUT_WATCHED.store(false, Ordering::SeqCst);
    });
}

/// Waits (up to a second) for the flyout to appear and moves it beside the tile.
fn move_flyout(p: &Placement) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1000) {
        if let Some(hwnd) = find_flyout() {
            let mut r = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
                return;
            }
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w <= 0 || h <= 0 {
                std::thread::sleep(Duration::from_millis(15));
                continue;
            }
            let (x, y) = flyout_origin(p, w, h);
            if (x, y) != (r.left, r.top) {
                let moved = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
                if let Err(e) = moved {
                    tracing::info!("tray: could not move the hidden-icons flyout: {e}");
                }
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// The fallback where icons can't be listed: Windows' own "Show hidden icons" flyout (Win+B
/// focuses the notification area; Enter opens the overflow chevron), moved beside the tile.
///
/// It toggles: with the flyout open (or closed a moment ago by this same click) nothing is sent.
/// Win+B and Enter then would land on an icon inside the notification area and start its app.
pub fn open_overflow(app: &AppHandle, args: OverflowArgs) -> SvcResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    if let Some(open) = find_flyout() {
        // Esc only goes to the window in front: close it that way when it is the flyout.
        if unsafe { GetForegroundWindow() } == open {
            super::util::send_combo(&[VK_ESCAPE])?;
        }
        return Ok(());
    }
    if just_closed() {
        return Ok(());
    }
    let place = placement(app, &args);
    super::util::win_plus('B')?;
    std::thread::sleep(Duration::from_millis(120));
    super::util::send_combo(&[VK_RETURN])?;
    if let Some(p) = place {
        move_flyout(&p);
    }
    watch_flyout();
    Ok(())
}
