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

fn power_items() -> Vec<QuickItem> {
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
