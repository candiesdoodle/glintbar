//! GlintBar's own quick menu (the Start button's right-click), built from the same shortcuts as
//! Windows' Win+X menu: %LOCALAPPDATA%\Microsoft\Windows\WinX\Group1..GroupN. Their names come
//! from the shell, so they read in the system's language. Windows 11 swaps a few of them as its
//! own menu does: Control Panel -> Settings, PowerShell -> Terminal (when installed), Mobility
//! Center only on a PC with a battery, Settings pages instead of their legacy shortcuts.
//!
//! Windows places its own Win+X menu by its hidden taskbar's Start button; this one opens above
//! the dock's Start button instead.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::UI::Shell::SIGDN_NORMALDISPLAY;

use super::pins::aumid_name;
use super::util::{com_init, item_name, shell_item};
use crate::error::{SvcError, SvcResult};
use crate::services::core::launch::{open, OpenArgs};

const SETTINGS_AUMID: &str = "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
const TERMINAL_AUMID: &str = "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct QuickItem {
    /// What `quick_menu_run` gets back: "lnk:<group>/<file>", "ms-settings:...", "terminal",
    /// "terminal-admin" or "power:<action>".
    pub id: String,
    pub name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickMenu {
    /// Top to bottom, as Windows shows them (highest group first).
    pub groups: Vec<Vec<QuickItem>>,
    /// The "Shut down or sign out" submenu (names in English, like the rest of GlintBar).
    pub power: Vec<QuickItem>,
}

fn winx_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("Microsoft").join("Windows").join("WinX"))
}

fn has_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return false;
    }
    // 128: no system battery, 255: unknown.
    status.BatteryFlag != 128 && status.BatteryFlag != 255
}

fn hibernate_allowed() -> bool {
    unsafe { windows::Win32::System::Power::IsPwrHibernateAllowed() }
}

/// The part of a WinX shortcut's file name after "NN - ": "Control Panel", "SystemAbout", ...
fn stem_of(file: &str) -> String {
    let base = file.strip_suffix(".lnk").unwrap_or(file);
    base.split_once(" - ").map(|(_, rest)| rest).unwrap_or(base).trim().to_string()
}

/// Windows 11's Settings pages for the legacy "page=..." shortcuts.
fn settings_page(stem: &str) -> Option<&'static str> {
    match stem {
        "SystemAbout" => Some("ms-settings:about"),
        "NetworkStatus" => Some("ms-settings:network-status"),
        "PowerAndSleep" => Some("ms-settings:powersleep"),
        "AppsAndFeatures" => Some("ms-settings:appsfeatures"),
        _ => None,
    }
}

fn shortcut_name(path: &Path) -> Option<String> {
    let item = shell_item(&path.to_string_lossy())?;
    item_name(&item, SIGDN_NORMALDISPLAY).filter(|n| !n.trim().is_empty())
}

/// One menu row for a WinX shortcut, or None when Windows would not show it.
fn item_for(group: &str, file: &str, path: &Path, terminal: Option<&str>) -> Option<QuickItem> {
    let stem = stem_of(file);
    let id = format!("lnk:{group}/{file}");
    match stem.as_str() {
        "Control Panel" => Some(QuickItem {
            id: "ms-settings:".into(),
            name: aumid_name(SETTINGS_AUMID).unwrap_or_else(|| "Settings".into()),
        }),
        "Mobility Center" if !has_battery() => None,
        "Windows PowerShell" => {
            // 01a is the plain one, 02a the "(Admin)" one.
            let admin = file.starts_with("02");
            match terminal {
                Some(t) => Some(QuickItem {
                    id: if admin { "terminal-admin" } else { "terminal" }.into(),
                    name: if admin { format!("{t} (Admin)") } else { t.to_string() },
                }),
                None => {
                    let name = shortcut_name(path).unwrap_or_else(|| "Windows PowerShell".into());
                    Some(QuickItem { id, name: if admin { format!("{name} (Admin)") } else { name } })
                }
            }
        }
        _ => {
            let name = shortcut_name(path).unwrap_or_else(|| stem.clone());
            let id = settings_page(&stem).map(|uri| uri.to_string()).unwrap_or(id);
            Some(QuickItem { id, name })
        }
    }
}

pub fn power_items() -> Vec<QuickItem> {
    let mut out = vec![
        QuickItem { id: "power:signout".into(), name: "Sign out".into() },
        QuickItem { id: "power:sleep".into(), name: "Sleep".into() },
    ];
    if hibernate_allowed() {
        out.push(QuickItem { id: "power:hibernate".into(), name: "Hibernate".into() });
    }
    out.push(QuickItem { id: "power:shutdown".into(), name: "Shut down".into() });
    out.push(QuickItem { id: "power:restart".into(), name: "Restart".into() });
    out
}

pub fn quick_menu() -> SvcResult<QuickMenu> {
    com_init();
    let dir = winx_dir().ok_or_else(|| SvcError::NotFound("no Win+X folder".into()))?;
    let mut group_dirs: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|e| SvcError::NotFound(format!("no Win+X folder: {e}")))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("Group"))
        .collect();
    // Group10 above Group9: by number, highest first.
    group_dirs.sort_by_key(|n| std::cmp::Reverse(n.trim_start_matches("Group").parse::<u32>().unwrap_or(0)));
    let terminal = aumid_name(TERMINAL_AUMID);

    let mut groups: Vec<Vec<QuickItem>> = Vec::new();
    for group in group_dirs {
        let mut files: Vec<String> = match std::fs::read_dir(dir.join(&group)) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.to_lowercase().ends_with(".lnk"))
                .collect(),
            Err(_) => continue,
        };
        // Windows lists each group's shortcuts by file name, highest first.
        files.sort_by(|a, b| b.to_lowercase().cmp(&a.to_lowercase()));
        // ...except that the plain PowerShell / Terminal (01a) comes before its "(Admin)" twin (02a).
        let is_ps = |f: &String| stem_of(f) == "Windows PowerShell";
        if let (Some(admin), Some(plain)) =
            (files.iter().position(|f| is_ps(f) && f.starts_with("02")), files.iter().position(|f| is_ps(f) && f.starts_with("01")))
        {
            if admin < plain {
                files.swap(admin, plain);
            }
        }
        let items: Vec<QuickItem> =
            files.iter().filter_map(|f| item_for(&group, f, &dir.join(&group).join(f), terminal.as_deref())).collect();
        if !items.is_empty() {
            groups.push(items);
        }
    }
    Ok(QuickMenu { groups, power: power_items() })
}

fn shutdown_exe(args: &[&str]) -> SvcResult<()> {
    let mut cmd = Command::new("shutdown.exe");
    cmd.args(args);
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    }
    cmd.spawn().map(|_| ()).map_err(|e| SvcError::Internal(format!("could not run shutdown: {e}")))
}

/// Fast startup on: shut down the way Start does (hybrid), so the next boot stays fast.
fn fast_startup() -> bool {
    hibernate_allowed()
        && crate::win::reg_dword(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled")
            == Some(1)
}

fn power(action: &str) -> SvcResult<()> {
    match action {
        "signout" => shutdown_exe(&["/l"]),
        // GlintBar Start's account menu.
        "lock" => unsafe { windows::Win32::System::Shutdown::LockWorkStation() }
            .map_err(|e| SvcError::Internal(format!("could not lock the PC: {e}"))),
        "sleep" => {
            // bHibernate = false: sleep, even where hibernation is on.
            if unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) } {
                Ok(())
            } else {
                Err(SvcError::Internal("Windows did not go to sleep".into()))
            }
        }
        "hibernate" => shutdown_exe(&["/h"]),
        "shutdown" => {
            if fast_startup() {
                shutdown_exe(&["/s", "/hybrid", "/t", "0"])
            } else {
                shutdown_exe(&["/s", "/t", "0"])
            }
        }
        "restart" => shutdown_exe(&["/r", "/t", "0"]),
        _ => Err(SvcError::bad_args("unknown power action")),
    }
}

/// Runs a row of the menu. Only ids `quick_menu` hands out are accepted: shortcuts inside the
/// WinX folder, Settings pages, Terminal and the power actions.
pub fn run(id: &str) -> SvcResult<()> {
    crate::services::core::smoke::guard("apps.quick_menu_run")?;
    if let Some(action) = id.strip_prefix("power:") {
        return power(action);
    }
    if id.starts_with("ms-settings:") {
        if id.contains(['"', ' ', '&']) {
            return Err(SvcError::bad_args("not a Settings page"));
        }
        return open(&OpenArgs { target: id.to_string(), args: None, verb: None, cwd: None });
    }
    if id == "terminal" || id == "terminal-admin" {
        return open(&OpenArgs {
            target: format!("shell:AppsFolder\\{TERMINAL_AUMID}"),
            args: None,
            verb: (id == "terminal-admin").then(|| "runas".to_string()),
            cwd: None,
        });
    }
    if let Some(rel) = id.strip_prefix("lnk:") {
        let (group, file) = rel.split_once('/').ok_or_else(|| SvcError::bad_args("not a Win+X shortcut"))?;
        let safe = |s: &str| !s.is_empty() && !s.contains(['\\', '/', ':']) && !s.contains("..");
        if !group.starts_with("Group") || !safe(group) || !safe(file) || !file.to_lowercase().ends_with(".lnk") {
            return Err(SvcError::bad_args("not a Win+X shortcut"));
        }
        let path = winx_dir().ok_or_else(|| SvcError::NotFound("no Win+X folder".into()))?.join(group).join(file);
        if !path.is_file() {
            return Err(SvcError::NotFound("that shortcut is gone".into()));
        }
        // The (Admin) PowerShell shortcut, where Terminal isn't installed.
        let admin = stem_of(file) == "Windows PowerShell" && file.starts_with("02");
        return open(&OpenArgs {
            target: path.to_string_lossy().into_owned(),
            args: None,
            verb: admin.then(|| "runas".to_string()),
            cwd: None,
        });
    }
    Err(SvcError::bad_args("unknown quick menu item"))
}

// ---- taking over Win+X and the Windows key ------------------------------------------------------
//
// Windows keeps Win+X and the Windows key for itself (RegisterHotKey refuses them), so a
// low-level keyboard hook takes them and tells the dock instead:
// - Win+X: the X is taken away while a Windows key is down.
// - The Windows key alone (pressed and released with no other key in between): its press is
//   kept from Windows until another key comes, then sent just before that key, so shortcuts
//   reach Windows as before and a lone press never does (Windows 11 26300 opened its Start
//   even after the masking key, which is kept for a press that did reach Windows, as with
//   Ctrl or Shift held). Win+E and other shortcuts work as before, and Ctrl+Esc still
//   opens Windows' Start. (A mask sent on the press does nothing: it lands before the press.)
//   Holding a key back needs every hook ahead of ours to answer in time (Windows ignores the
//   chain's verdict when one is slow), which is why the dock's own Esc hook runs on its own
//   thread, not the UI thread.
// `keys_take` says which of the two the dock wants. The hook exists only while the `apps/winx`
// topic is subscribed: the Apps tile subscribes while either option is on and the dock is shown. Its own thread with a message loop; the callback does no more than
// compare a few numbers (Windows drops hooks that are slow to answer). Input to an elevated
// window never reaches it, so there Windows' own menu still opens.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use tauri::{AppHandle, Manager};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

static HOOK_APP: Mutex<Option<AppHandle>> = Mutex::new(None);
static HOOK_WANTED: AtomicBool = AtomicBool::new(false);
static HOOK_RUNNING: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// The X of a Win+X we took is still down (its repeats and its release are taken too).
static X_TAKEN: AtomicBool = AtomicBool::new(false);
/// What the dock wants taken (`keys_take`).
static TAKE_X: AtomicBool = AtomicBool::new(true);
static TAKE_WIN: AtomicBool = AtomicBool::new(false);
/// A Windows key is down, and no other key was pressed since.
static WIN_HELD: AtomicBool = AtomicBool::new(false);
static WIN_ALONE: AtomicBool = AtomicBool::new(false);
/// The press of the Windows key held now was kept from Windows (it may still be the dock's
/// Start); `WIN_VK` says which key, `WIN_LAST` when the hook last saw it (event time, ms).
static WIN_SWALLOWED: AtomicBool = AtomicBool::new(false);
static WIN_VK: AtomicU32 = AtomicU32::new(0);
static WIN_LAST: AtomicU32 = AtomicU32::new(0);

const VK_X: u32 = 0x58;
/// An unassigned key: pressed while Windows is down, so releasing Windows doesn't open Start.
const VK_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WinXPressed {
    /// The dock window on the screen with the pointer: that one opens the menu.
    label: String,
    /// Unix ms; a new value per press.
    at: u64,
    /// "x" (Win+X: the quick menu) or "win" (the Windows key alone: Start).
    key: &'static str,
}

/// Which keys the dock takes while the hook runs.
pub fn keys_take(x: bool, win: bool) {
    TAKE_X.store(x, Ordering::SeqCst);
    TAKE_WIN.store(win, Ordering::SeqCst);
}

fn down(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000) != 0
}

/// The Windows key `win` goes down for Windows (its real press was kept back).
fn press_windows_key(win: VIRTUAL_KEY) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: win, wScan: 0, dwFlags: KEYBD_EVENT_FLAGS(0), time: 0, dwExtraInfo: 0 },
        },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn mask_windows_key() {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MASK,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(false), key(true)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// The masking key, then the release of the Windows key `win` (the real one is held back).
fn release_after_mask(win: VIRTUAL_KEY) {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(VK_MASK, false), key(VK_MASK, true), key(win, true)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Off the hook's thread: which dock is on the pointer's screen, then tell the UI.
fn announce(key: &'static str) {
    let app = HOOK_APP.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let Some(app) = app else { return };
    std::thread::spawn(move || {
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let mut label = "main".to_string();
        for (name, window) in app.webview_windows() {
            let Ok(Some(m)) = window.current_monitor() else { continue };
            let (p, s) = (m.position(), m.size());
            if pt.x >= p.x && pt.x < p.x + s.width as i32 && pt.y >= p.y && pt.y < p.y + s.height as i32 {
                label = name;
                break;
            }
        }
        if key == "win" {
            // Up first, even over a full-screen game, so the page can open Start.
            crate::services::shell::window::bring_up_for_start(&label);
        }
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        crate::events::emit(&app, "apps", "winx", &WinXPressed { label, at, key });
    });
}

unsafe extern "system" fn key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let injected = info.flags.0 & LLKHF_INJECTED.0 != 0;
        let is_win = info.vkCode == VK_LWIN.0 as u32 || info.vkCode == VK_RWIN.0 as u32;
        let key_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        if !injected {
            let other = down(VK_SHIFT) || down(VK_CONTROL) || down(VK_MENU);
            if is_win && key_down {
                // A repeat comes within a moment of the last event; a press after a release the
                // hook missed (it was off for a moment) does not.
                let last = WIN_LAST.swap(info.time, Ordering::SeqCst);
                let repeat = WIN_HELD.load(Ordering::SeqCst) && info.time.wrapping_sub(last) < 1000;
                if repeat {
                    if WIN_SWALLOWED.load(Ordering::SeqCst) {
                        return LRESULT(1);
                    }
                } else {
                    WIN_HELD.store(true, Ordering::SeqCst);
                    WIN_ALONE.store(true, Ordering::SeqCst);
                    WIN_SWALLOWED.store(false, Ordering::SeqCst);
                    if TAKE_WIN.load(Ordering::SeqCst) && !other {
                        // Kept from Windows until it turns out to be a shortcut (another key
                        // comes): a lone press never reaches it, so its Start can't open.
                        WIN_VK.store(info.vkCode, Ordering::SeqCst);
                        WIN_SWALLOWED.store(true, Ordering::SeqCst);
                        return LRESULT(1);
                    }
                }
            } else if is_win {
                let alone = WIN_ALONE.swap(false, Ordering::SeqCst);
                WIN_HELD.store(false, Ordering::SeqCst);
                if WIN_SWALLOWED.swap(false, Ordering::SeqCst) {
                    // Windows never saw this press: its release goes nowhere either.
                    if alone {
                        announce("win");
                    }
                    return LRESULT(1);
                }
                if alone && !other && TAKE_WIN.load(Ordering::SeqCst) {
                    release_after_mask(VIRTUAL_KEY(info.vkCode as u16));
                    announce("win");
                    return LRESULT(1);
                }
            } else if key_down {
                WIN_ALONE.store(false, Ordering::SeqCst);
                let taken_x = info.vkCode == VK_X && TAKE_X.load(Ordering::SeqCst) && !other;
                if !taken_x && WIN_SWALLOWED.swap(false, Ordering::SeqCst) {
                    // A shortcut after all (Win+E, Win+Shift+S, ...): Windows gets the press
                    // first (input sent from here is handled before the key being hooked).
                    press_windows_key(VIRTUAL_KEY(WIN_VK.load(Ordering::SeqCst) as u16));
                }
            }
        }
        if info.vkCode == VK_X && !injected && TAKE_X.load(Ordering::SeqCst) {
            if key_down {
                let swallowed = WIN_SWALLOWED.load(Ordering::SeqCst);
                let win = swallowed || down(VK_LWIN) || down(VK_RWIN);
                let other = down(VK_SHIFT) || down(VK_CONTROL) || down(VK_MENU);
                if win && !other {
                    if !X_TAKEN.swap(true, Ordering::SeqCst) {
                        // With the press kept from Windows there is nothing to mask.
                        if !swallowed {
                            mask_windows_key();
                        }
                        announce("x");
                    }
                    return LRESULT(1);
                }
            } else if (msg == WM_KEYUP || msg == WM_SYSKEYUP) && X_TAKEN.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// `apps/winx` subscribed: install the hook (once).
pub fn start_hook(app: AppHandle, _generation: u64) {
    *HOOK_APP.lock().unwrap_or_else(|p| p.into_inner()) = Some(app);
    HOOK_WANTED.store(true, Ordering::SeqCst);
    if HOOK_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| loop {
        // Loops when the topic came back while this thread was on its way out.
        while HOOK_WANTED.load(Ordering::SeqCst) {
            let module = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
            let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), module, 0) } {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!("Win+X: no keyboard hook, Windows' own menu stays: {e}");
                    // No retrying in a loop: the next subscription tries again.
                    HOOK_WANTED.store(false, Ordering::SeqCst);
                    break;
                }
            };
            HOOK_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            tracing::info!(
                win_x = TAKE_X.load(Ordering::SeqCst),
                windows_key = TAKE_WIN.load(Ordering::SeqCst),
                "keyboard hook on: GlintBar takes Win+X and/or the Windows key"
            );
            // Asked to stop before the thread id was known: don't wait for a WM_QUIT.
            if HOOK_WANTED.load(Ordering::SeqCst) {
                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
            }
            HOOK_THREAD.store(0, Ordering::SeqCst);
            let _ = unsafe { UnhookWindowsHookEx(hook) };
            X_TAKEN.store(false, Ordering::SeqCst);
            WIN_HELD.store(false, Ordering::SeqCst);
            WIN_ALONE.store(false, Ordering::SeqCst);
            tracing::info!("keyboard hook off: Win+X and the Windows key are Windows' again");
        }
        HOOK_RUNNING.store(false, Ordering::SeqCst);
        // Wanted again in the instant after the last check: keep this thread (start_hook saw it
        // still running and left it to us).
        if !(HOOK_WANTED.load(Ordering::SeqCst) && !HOOK_RUNNING.swap(true, Ordering::SeqCst)) {
            break;
        }
    });
}

/// `apps/winx` no longer subscribed (option off, dock hidden) or the app is exiting.
pub fn stop_hook() {
    HOOK_WANTED.store(false, Ordering::SeqCst);
    let thread = HOOK_THREAD.load(Ordering::SeqCst);
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}
