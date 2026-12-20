//! File search through Everything (voidtools), found on its own: GlintBar Start uses it when it
//! is installed, with no setting. Everything answers queries over its documented IPC (the one
//! its SDK wraps): a WM_COPYDATA "query2" to its tray window, and the results come back as a
//! WM_COPYDATA to a window of ours. No DLL or es.exe is needed.
//!
//! Only the Everything app (the tray icon) answers, not its service. If Everything is installed
//! but its app isn't running, it is started in the background (`-startup`: tray only, no window)
//! at most once a minute; until its database is loaded, searches report "starting".

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, PeekMessageW, RegisterClassW,
    SendMessageTimeoutW, HWND_MESSAGE, MSG, PM_REMOVE, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA,
    WNDCLASSW,
};

use crate::error::{SvcError, SvcResult};
use crate::services::core::launch::{open, OpenArgs};

/// Everything 1.4's tray window, then 1.5 alpha's.
const WINDOW_CLASSES: [&str; 2] = ["EVERYTHING_TASKBAR_NOTIFICATION", "EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"];
const QUERY2W: usize = 18;
const REPLY_ID: u32 = 0x474C_4E54; // "GLNT"
const REQUEST_FULL_PATH: u32 = 0x4;
const REQUEST_SIZE: u32 = 0x10;
const REQUEST_DATE_MODIFIED: u32 = 0x40;
const SORT_DATE_MODIFIED_DESCENDING: u32 = 14;
const ITEM_FOLDER: u32 = 0x1;
const TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EverythingItem {
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub size: Option<u64>,
    /// Unix ms.
    pub modified: Option<i64>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EverythingResults {
    /// "ready", "starting" (just started; ask again shortly) or "missing" (not installed).
    pub state: &'static str,
    pub items: Vec<EverythingItem>,
}

static LAST_START: Mutex<Option<Instant>> = Mutex::new(None);

thread_local! {
    static REPLY: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// Everything.exe, from its uninstall entry (per machine, 32-bit, per user) or the usual folders.
fn exe() -> Option<PathBuf> {
    let keys = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Everything"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Everything"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Everything"),
    ];
    for (root, key) in keys {
        if let Some(dir) = crate::win::reg_string(root, key, "InstallLocation") {
            let p = PathBuf::from(dir.trim_matches('"')).join("Everything.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var_os(v))
        .map(|d| PathBuf::from(d).join("Everything").join("Everything.exe"))
        .find(|p| p.is_file())
}

fn everything_window() -> Option<HWND> {
    WINDOW_CLASSES
        .iter()
        .find_map(|c| unsafe { FindWindowW(&HSTRING::from(*c), PCWSTR::null()) }.ok().filter(|h| !h.is_invalid()))
}

/// Starts Everything's tray app in the background, at most once a minute.
fn start_in_background(exe: &PathBuf) -> bool {
    let mut last = LAST_START.lock().unwrap_or_else(|p| p.into_inner());
    if last.map(|t| t.elapsed() < Duration::from_secs(60)).unwrap_or(false) {
        return false;
    }
    *last = Some(Instant::now());
    let ok = std::process::Command::new(exe).arg("-startup").spawn().is_ok();
    tracing::info!(ok, "Everything: its app was not running; started it in the background");
    ok
}

unsafe extern "system" fn reply_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lparam.0 != 0 {
        let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
        if cds.dwData == REPLY_ID as usize && !cds.lpData.is_null() {
            let bytes = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }.to_vec();
            REPLY.with(|r| *r.borrow_mut() = Some(bytes));
            return LRESULT(1);
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn reply_window() -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW { lpfnWndProc: Some(reply_proc), hInstance: instance.into(), lpszClassName: w!("GlintBarEverythingReply"), ..Default::default() };
        // Fails harmlessly once registered.
        RegisterClassW(&class);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("GlintBarEverythingReply"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .ok()
    }
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8).map(|s| u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// EVERYTHING_IPC_LIST2: 5 DWORDs, then (flags, data offset) per item; each item's data is its
/// requested fields in flag order: full path (DWORD length + text + NUL), size, date modified.
fn parse(b: &[u8]) -> Vec<EverythingItem> {
    let mut out = Vec::new();
    let num = u32_at(b, 4).unwrap_or(0) as usize;
    for i in 0..num.min(500) {
        let (Some(flags), Some(off)) = (u32_at(b, 20 + i * 8), u32_at(b, 24 + i * 8)) else { break };
        let mut p = off as usize;
        let Some(len) = u32_at(b, p) else { break };
        p += 4;
        let end = p + len as usize * 2;
        let Some(raw) = b.get(p..end) else { break };
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let path = String::from_utf16_lossy(&units);
        p = end + 2;
        let size = u64_at(b, p).filter(|&s| s != u64::MAX);
        let ft = u64_at(b, p + 8).filter(|&t| t != 0 && t != u64::MAX);
        let folder = flags & ITEM_FOLDER != 0;
        let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
        out.push(EverythingItem {
            name,
            path,
            folder,
            size: if folder { None } else { size },
            modified: ft.map(super::model::filetime_to_unix_ms),
        });
    }
    out
}

fn query(target: HWND, text: &str, limit: u32) -> Option<Vec<EverythingItem>> {
    let mine = reply_window()?;
    REPLY.with(|r| *r.borrow_mut() = None);
    let mut buf: Vec<u8> = Vec::with_capacity(28 + text.len() * 2 + 2);
    for v in [mine.0 as usize as u32, REPLY_ID, 0, 0, limit, REQUEST_FULL_PATH | REQUEST_SIZE | REQUEST_DATE_MODIFIED, SORT_DATE_MODIFIED_DESCENDING] {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    for u in text.encode_utf16().chain(std::iter::once(0)) {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    let cds = COPYDATASTRUCT { dwData: QUERY2W, cbData: buf.len() as u32, lpData: buf.as_mut_ptr() as *mut _ };
    let mut result = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(mine.0 as usize),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            TIMEOUT.as_millis() as u32,
            Some(&mut result as *mut usize),
        )
    };
    let deadline = Instant::now() + TIMEOUT;
    let mut reply = None;
    if sent.0 != 0 && result != 0 {
        // The answer is sent to our window, from Everything's thread: keep pumping until it is in.
        while Instant::now() < deadline {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
            reply = REPLY.with(|r| r.borrow_mut().take());
            if reply.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let _ = unsafe { DestroyWindow(mine) };
    reply.map(|b| parse(&b))
}

/// Up to `limit` files and folders matching `text` (Everything's own search syntax), newest first.
pub fn search(text: &str, limit: u32) -> EverythingResults {
    let text = text.trim();
    let limit = limit.clamp(1, 100);
    let window = match everything_window() {
        Some(w) => w,
        None => {
            let Some(exe) = exe() else { return EverythingResults { state: "missing", items: Vec::new() } };
            start_in_background(&exe);
            // Its window appears within a moment; the database may take a little longer.
            let until = Instant::now() + Duration::from_secs(3);
            let mut found = None;
            while Instant::now() < until {
                found = everything_window();
                if found.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            match found {
                Some(w) => w,
                None => return EverythingResults { state: "starting", items: Vec::new() },
            }
        }
    };
    if text.is_empty() {
        return EverythingResults { state: "ready", items: Vec::new() };
    }
    match query(window, text, limit) {
        Some(items) => EverythingResults { state: "ready", items },
        // No answer yet: usually still loading its database right after it started.
        None => EverythingResults { state: "starting", items: Vec::new() },
    }
}

/// Opens Everything's own window with this search.
pub fn open_search(text: &str) -> SvcResult<()> {
    let exe = exe().ok_or_else(|| SvcError::NotFound("Everything is not installed".into()))?;
    let clean: String = text.chars().filter(|c| *c != '"').collect();
    open(&OpenArgs {
        target: exe.to_string_lossy().into_owned(),
        args: Some(format!("-s \"{}\"", clean.trim())),
        verb: None,
        cwd: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(items: &[(u32, &str, u64, u64)]) -> Vec<u8> {
        let mut head: Vec<u8> = Vec::new();
        for v in [items.len() as u32, items.len() as u32, 0, 0x54, 14] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        let mut data: Vec<u8> = Vec::new();
        let base = 20 + items.len() * 8;
        let mut index: Vec<u8> = Vec::new();
        for (flags, path, size, ft) in items {
            index.extend_from_slice(&flags.to_le_bytes());
            index.extend_from_slice(&((base + data.len()) as u32).to_le_bytes());
            let units: Vec<u16> = path.encode_utf16().collect();
            data.extend_from_slice(&(units.len() as u32).to_le_bytes());
            for u in units.iter().chain(std::iter::once(&0u16)) {
                data.extend_from_slice(&u.to_le_bytes());
            }
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&ft.to_le_bytes());
        }
        [head, index, data].concat()
    }

    #[test]
    fn reads_a_query2_reply() {
        let b = reply(&[(0, r"C:\Users\you\Downloads\GlintBar setup.exe", 4_990_801, 134_098_272_360_000_000), (1, r"D:\Steam", u64::MAX, 0)]);
        let items = parse(&b);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "GlintBar setup.exe");
        assert_eq!(items[0].size, Some(4_990_801));
        assert!(items[0].modified.unwrap() > 1_700_000_000_000);
        assert!(items[1].folder);
        assert_eq!(items[1].name, "Steam");
        assert_eq!(items[1].size, None);
        assert_eq!(items[1].modified, None);
    }

    #[test]
    fn survives_a_cut_reply() {
        let b = reply(&[(0, r"C:\a.txt", 1, 1)]);
        assert!(parse(&b[..b.len() - 20]).len() <= 1);
        assert!(parse(&b[..10]).is_empty());
    }
}
