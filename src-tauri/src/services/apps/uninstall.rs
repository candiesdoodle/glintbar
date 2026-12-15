//! Uninstalling an app from GlintBar Start: the app's own uninstaller (the command Windows keeps
//! under ...\CurrentVersion\Uninstall, the one "Installed apps" runs), or, for a packaged (Store)
//! app, removal by Windows for this user.
//!
//! Two steps, so nothing runs on a guess: `plan` says what was found and how (the UI asks first
//! where the match is by name only, and always for a packaged app, which has no uninstaller window
//! of its own), `run` takes the plan's token, reads the registry again and starts it. The UI never
//! hands over a command line.

use serde::{Deserialize, Serialize};
use windows::core::{HSTRING, PWSTR};
use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Management::Deployment::PackageManager;
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

use crate::error::{SvcError, SvcResult};
use crate::services::core::{launch, smoke};

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

/// One program Windows lists as installed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// "HKLM", "HKLM32" or "HKCU".
    pub hive: &'static str,
    /// The key's own name (a product code for MSI packages).
    pub key: String,
    pub name: String,
    pub command: String,
    pub location: String,
    pub icon: String,
    pub msi: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanArgs {
    pub name: String,
    #[serde(default)]
    pub exe: Option<String>,
    #[serde(default)]
    pub aumid: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// "program" (its uninstaller), "store" (Windows removes it) or "none" (nothing found: the UI
    /// opens Windows' Installed apps).
    pub kind: String,
    /// What Windows calls it; shown when the UI asks.
    pub title: String,
    /// "folder", "icon", "uninstaller" or "name" for a program; "package" for a store app.
    pub matched_by: String,
    /// For `run`. Empty for "none".
    pub token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunArgs {
    pub token: String,
}

fn none() -> Plan {
    Plan { kind: "none".into(), title: String::new(), matched_by: String::new(), token: String::new() }
}

/// A path as the registry writes it, for comparing: no quotes, no icon index, lowercase, no
/// trailing backslash.
fn norm_path(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').to_string();
    if let Some(i) = s.rfind(',') {
        let tail = s[i + 1..].trim();
        if !tail.is_empty() && tail.trim_start_matches('-').chars().all(|c| c.is_ascii_digit()) {
            s.truncate(i);
        }
    }
    s.trim().trim_matches('"').trim_end_matches('\\').to_lowercase()
}

/// The program and its arguments in an uninstall command: `"C:\a b\unins.exe" /S`,
/// `C:\a b\unins.exe /S`, `MsiExec.exe /X{...}`.
pub fn split_command(command: &str) -> Option<(String, String)> {
    let c = command.trim();
    if c.is_empty() {
        return None;
    }
    if let Some(rest) = c.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].trim();
        if exe.is_empty() {
            return None;
        }
        return Some((exe.to_string(), rest[end + 1..].trim().to_string()));
    }
    // Unquoted, possibly with spaces in the path: the program ends at the first ".exe". ASCII
    // lowercase keeps every byte offset (a full lowercase can change a string's length).
    let lower = c.to_ascii_lowercase();
    match lower.find(".exe") {
        Some(i) => {
            let end = i + 4;
            let after = &c[end..];
            if !after.is_empty() && !after.starts_with(char::is_whitespace) {
                return None;
            }
            Some((c[..end].trim().to_string(), after.trim().to_string()))
        }
        // No ".exe" to say where the program ends: only a bare command name (rundll32 x.dll,Fn)
        // splits safely; a path with spaces could be cut anywhere.
        None => match c.split_once(char::is_whitespace) {
            Some((exe, args)) if !exe.contains('\\') && !exe.contains('/') => Some((exe.to_string(), args.trim().to_string())),
            Some(_) => None,
            None => Some((c.to_string(), String::new())),
        },
    }
}

/// "{8-4-4-4-12 hex}": the only shape that goes into msiexec's arguments.
fn is_product_code(key: &str) -> bool {
    let b = key.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && b[1..37].iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// What to start for `e`: an MSI product is removed with msiexec /x (its registry command is
/// often the "change" one, /I), anything else with its own command.
pub fn launch_of(e: &Entry) -> Option<(String, String)> {
    let is_code = is_product_code(&e.key);
    if is_code && (e.msi || e.command.to_lowercase().contains("msiexec")) {
        return Some(("msiexec.exe".to_string(), format!("/x{}", e.key)));
    }
    split_command(&e.command)
}

/// Folders too general to say which program lives there.
fn too_general(dir: &str) -> bool {
    let d = dir.trim_end_matches('\\');
    // Anything inside the Windows folder, a drive's root, a profile itself.
    let in_windows = d.get(1..).map(|rest| rest == ":\\windows" || rest.starts_with(":\\windows\\")).unwrap_or(false);
    let users = d.get(1..).map(|rest| rest == ":\\users" || (rest.starts_with(":\\users\\") && !rest[8..].contains('\\'))).unwrap_or(false);
    d.len() <= 3
        || in_windows
        || users
        || d.ends_with("\\common files")
        || d.ends_with("\\package cache")
        || d.ends_with("\\appdata")
        || d.ends_with("\\program files")
        || d.ends_with("\\program files (x86)")
        || d.ends_with("\\programdata")
        || d.ends_with("\\appdata\\local")
        || d.ends_with("\\appdata\\roaming")
        || d.ends_with("\\appdata\\local\\programs")
}

fn inside(exe: &str, dir: &str) -> bool {
    !dir.is_empty() && !too_general(dir) && exe.len() > dir.len() + 1 && exe.starts_with(dir) && exe.as_bytes()[dir.len()] == b'\\'
}

/// The entry for the program at `exe` (lowercase path) called `name`, and how it was found. In
/// order of trust: the entry's install folder holds the program (the deepest such folder wins),
/// its icon is the program, its uninstaller sits in a folder that holds the program, and last
/// its name is the app's name.
pub fn pick<'a>(entries: &'a [Entry], exe: Option<&str>, name: &str) -> Option<(&'a Entry, &'static str)> {
    if let Some(exe) = exe.map(norm_path).filter(|e| !e.is_empty()) {
        let folders: Vec<(&Entry, usize)> =
            entries.iter().filter_map(|e| Some((e, norm_path(&e.location))).filter(|(_, loc)| inside(&exe, loc)).map(|(e, loc)| (e, loc.len()))).collect();
        match deepest(&folders) {
            Deepest::One(e) => return Some((e, "folder")),
            // Two entries claim the same folder (a suite's parts): no telling which.
            Deepest::Tie => return None,
            Deepest::None => {}
        }
        // A program inside the Windows folder is never some entry's own icon (msiexec, explorer).
        let own = exe.rsplit_once('\\').map(|(dir, _)| !too_general(dir)).unwrap_or(false);
        if own {
            let mut icons = entries.iter().filter(|e| norm_path(&e.icon) == exe);
            if let Some(first) = icons.next() {
                return if icons.next().is_some() { None } else { Some((first, "icon")) };
            }
        }
        let uninstallers: Vec<(&Entry, usize)> = entries
            .iter()
            .filter(|e| !e.msi)
            .filter_map(|e| {
                let (program, _) = split_command(&e.command)?;
                let program = norm_path(&program);
                let dir = program.rsplit_once('\\')?.0.to_string();
                inside(&exe, &dir).then_some((e, dir.len()))
            })
            .collect();
        match deepest(&uninstallers) {
            Deepest::One(e) => return Some((e, "uninstaller")),
            // A launcher that uninstalls every game it holds (Steam): not this program's own.
            Deepest::Tie => return None,
            Deepest::None => {}
        }
    }
    let wanted = name.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let mut same = entries.iter().filter(|e| e.name.trim().to_lowercase() == wanted);
    let first = same.next()?;
    // Two programs of one name: no telling which.
    if same.next().is_some() {
        return None;
    }
    Some((first, "name"))
}

enum Deepest<'a> {
    None,
    One(&'a Entry),
    Tie,
}

/// The candidate with the longest folder, unless another shares that length.
fn deepest<'a>(found: &[(&'a Entry, usize)]) -> Deepest<'a> {
    let Some(best) = found.iter().map(|(_, len)| *len).max() else { return Deepest::None };
    let mut top = found.iter().filter(|(_, len)| *len == best);
    match (top.next(), top.next()) {
        (Some((e, _)), None) => Deepest::One(e),
        _ => Deepest::Tie,
    }
}

fn hive_of(name: &str) -> Option<(HKEY, &'static str, &'static str)> {
    match name {
        "HKLM" => Some((HKEY_LOCAL_MACHINE, UNINSTALL, "HKLM")),
        "HKLM32" => Some((HKEY_LOCAL_MACHINE, UNINSTALL_32, "HKLM32")),
        "HKCU" => Some((HKEY_CURRENT_USER, UNINSTALL, "HKCU")),
        _ => None,
    }
}

fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..4096u32 {
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let code = unsafe { RegEnumKeyExW(key, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
        if code == ERROR_NO_MORE_ITEMS {
            break;
        }
        // One key that can't be read doesn't end the list.
        if code != ERROR_SUCCESS {
            continue;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    unsafe {
        let _ = RegCloseKey(key);
    }
    out
}

fn read_entry(root: HKEY, path: &str, hive: &'static str, key: &str) -> Option<Entry> {
    let sub = format!("{path}\\{key}");
    let text = |value: &str| crate::win::reg_string(root, &sub, value).unwrap_or_default();
    let name = text("DisplayName");
    let command = text("UninstallString");
    // Parts of other products, updates and entries Windows hides are not apps to uninstall.
    if name.trim().is_empty() || command.trim().is_empty() {
        return None;
    }
    if crate::win::reg_dword(root, &sub, "SystemComponent") == Some(1) || !text("ParentKeyName").is_empty() {
        return None;
    }
    Some(Entry {
        hive,
        key: key.to_string(),
        name,
        command,
        location: text("InstallLocation"),
        icon: text("DisplayIcon"),
        msi: crate::win::reg_dword(root, &sub, "WindowsInstaller") == Some(1),
    })
}

fn entries() -> Vec<Entry> {
    let mut out = Vec::new();
    for hive in ["HKCU", "HKLM", "HKLM32"] {
        if let Some((root, path, label)) = hive_of(hive) {
            for key in subkeys(root, path) {
                if let Some(e) = read_entry(root, path, label, &key) {
                    out.push(e);
                }
            }
        }
    }
    out
}

/// "Family!App" for a packaged app; unpackaged apps have ids without "!" or with a path in them.
fn family_of(aumid: &str) -> Option<&str> {
    let (family, app) = aumid.split_once('!')?;
    if family.is_empty() || app.is_empty() || family.contains('\\') || family.contains('{') || !family.contains('_') {
        return None;
    }
    Some(family)
}

/// What a family's package is to this user.
enum Found {
    /// (full name, display name): an app the user can remove.
    App(String, String),
    /// Installed, but part of Windows: not for removing.
    Protected,
    Missing,
}

/// An app of its own: not a framework, a resource pack, an optional add-on or part of Windows.
fn removable(p: &Package) -> bool {
    !p.IsFramework().unwrap_or(true)
        && !p.IsResourcePackage().unwrap_or(true)
        && !p.IsOptional().unwrap_or(true)
        && p.SignatureKind().map(|k| k != PackageSignatureKind::System).unwrap_or(false)
}

fn package(family: &str) -> Found {
    super::util::com_init();
    let found = PackageManager::new().and_then(|m| m.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(family)));
    let Ok(found) = found else { return Found::Missing };
    let mut any = false;
    for p in found {
        any = true;
        if !removable(&p) {
            continue;
        }
        let full = p.Id().and_then(|id| id.FullName()).map(|s| s.to_string()).unwrap_or_default();
        if full.is_empty() {
            continue;
        }
        return Found::App(full, p.DisplayName().map(|s| s.to_string()).unwrap_or_default());
    }
    if any {
        Found::Protected
    } else {
        Found::Missing
    }
}

/// Call from the COM worker (the package lookup is WinRT).
pub fn plan(args: PlanArgs) -> SvcResult<Plan> {
    if let Some(family) = args.aumid.as_deref().and_then(family_of) {
        match package(family) {
            Found::App(full, title) => {
                return Ok(Plan {
                    kind: "store".into(),
                    title: if title.trim().is_empty() { args.name.clone() } else { title },
                    matched_by: "package".into(),
                    token: format!("pkg:{full}"),
                })
            }
            Found::Protected => return Ok(none()),
            // An id that only looks like a package's: a program after all.
            Found::Missing => {}
        }
    }
    let list = entries();
    Ok(match pick(&list, args.exe.as_deref(), &args.name) {
        Some((e, by)) if launch_of(e).is_some() => {
            Plan { kind: "program".into(), title: e.name.clone(), matched_by: by.into(), token: format!("reg:{}:{}", e.hive, e.key) }
        }
        _ => none(),
    })
}

/// Call from the COM worker. Starts the uninstaller (it asks its own questions, and for
/// administrator rights if it needs them), or has Windows remove the package for this user.
pub fn run(args: RunArgs) -> SvcResult<()> {
    if let Some(full) = args.token.strip_prefix("pkg:") {
        if full.is_empty() || full.contains(char::is_whitespace) {
            return Err(SvcError::bad_args("not a package name"));
        }
        smoke::guard("apps.uninstall")?;
        super::util::com_init();
        let manager = PackageManager::new()?;
        // The same test `plan` applied, on the package as it is now: only this user's own app.
        let found = manager
            .FindPackageByUserSecurityIdPackageFullName(&HSTRING::new(), &HSTRING::from(full))
            .map_err(|_| SvcError::NotFound("That app is no longer installed".into()))?;
        if !removable(&found) {
            return Err(SvcError::Denied("That package is part of Windows or of another app".into()));
        }
        let result = manager.RemovePackageAsync(&HSTRING::from(full))?.join()?;
        let code = result.ExtendedErrorCode()?;
        if code.is_err() {
            let text = result.ErrorText().map(|s| s.to_string()).unwrap_or_default();
            return Err(SvcError::Internal(if text.trim().is_empty() { format!("Windows could not remove the app ({code:?})") } else { text }));
        }
        // Gone now: the next read of the installed apps is a fresh one.
        super::installed::expect_changes(std::time::Duration::from_secs(30));
        return Ok(());
    }
    let rest = args.token.strip_prefix("reg:").ok_or_else(|| SvcError::bad_args("unknown uninstall token"))?;
    let (hive, key) = rest.split_once(':').ok_or_else(|| SvcError::bad_args("unknown uninstall token"))?;
    let (root, path, label) = hive_of(hive).ok_or_else(|| SvcError::bad_args("unknown uninstall token"))?;
    // Only a key that is there, by the name Windows gives it: nothing built from the token.
    let key = subkeys(root, path).into_iter().find(|k| k == key).ok_or_else(|| SvcError::NotFound("Windows no longer lists that app as installed".into()))?;
    let key = key.as_str();
    let entry = read_entry(root, path, label, key).ok_or_else(|| SvcError::NotFound("Windows no longer lists that app as installed".into()))?;
    let (program, arguments) = launch_of(&entry).ok_or_else(|| SvcError::Unsupported("That app's uninstall command can't be run from here".into()))?;
    tracing::info!(app = %entry.name, "starting an app's uninstaller");
    launch::open(&launch::OpenArgs { target: program, args: if arguments.is_empty() { None } else { Some(arguments) }, verb: None, cwd: None })?;
    // Nothing says when the uninstaller finishes (or whether the user goes through with it): for
    // a while Start reads the installed apps afresh each time it opens.
    super::installed::expect_changes(std::time::Duration::from_secs(15 * 60));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, name: &str, command: &str, location: &str, icon: &str) -> Entry {
        Entry { hive: "HKLM", key: key.into(), name: name.into(), command: command.into(), location: location.into(), icon: icon.into(), msi: false }
    }

    #[test]
    fn uninstall_commands_split_into_program_and_arguments() {
        assert_eq!(split_command(r#""C:\Program Files\App One\unins000.exe" /SILENT"#), Some((r"C:\Program Files\App One\unins000.exe".into(), "/SILENT".into())));
        assert_eq!(split_command(r"C:\Program Files\App One\uninstall.exe /S _?=C:\x"), Some((r"C:\Program Files\App One\uninstall.exe".into(), r"/S _?=C:\x".into())));
        assert_eq!(split_command(r"C:\Tools\remove.exe"), Some((r"C:\Tools\remove.exe".into(), String::new())));
        assert_eq!(split_command("MsiExec.exe /I{AAAA-1}"), Some(("MsiExec.exe".into(), "/I{AAAA-1}".into())));
        assert_eq!(split_command("rundll32 setup.dll,Remove"), Some(("rundll32".into(), "setup.dll,Remove".into())));
        // Letters whose lowercase is longer or shorter (a Turkish profile name) keep their place.
        assert_eq!(
            split_command("C:\\Users\\\u{130}lker K\u{212a}\\App\\unins000.EXE /S"),
            Some(("C:\\Users\\\u{130}lker K\u{212a}\\App\\unins000.EXE".into(), "/S".into()))
        );
        // A path with spaces and no ".exe" could be cut anywhere: not run.
        assert_eq!(split_command(r"C:\Program Files\App\remove.bat /s"), None);
        assert_eq!(split_command("   "), None);
        assert_eq!(split_command(r#""" /x"#), None);
        // ".exe" in the middle of a word is not the end of the program.
        assert_eq!(split_command(r"C:\a\b.exefoo /x"), None);
    }

    #[test]
    fn msi_products_are_removed_not_changed() {
        let mut e = entry("{11111111-2222-3333-4444-555555555555}", "Suite", "MsiExec.exe /I{11111111-2222-3333-4444-555555555555}", "", "");
        e.msi = true;
        assert_eq!(launch_of(&e), Some(("msiexec.exe".into(), "/x{11111111-2222-3333-4444-555555555555}".into())));
        // A key that only looks like a product code never reaches msiexec's arguments.
        let mut odd = entry("{a} /qn {b}", "Odd", "MsiExec.exe /I{a}", "", "");
        odd.msi = true;
        assert_eq!(launch_of(&odd), Some(("MsiExec.exe".into(), "/I{a}".into())));
        // Not an MSI product: its own command, as written.
        let own = entry("Editor", "Editor", r#""C:\Apps\Editor\unins000.exe""#, "", "");
        assert_eq!(launch_of(&own), Some((r"C:\Apps\Editor\unins000.exe".into(), String::new())));
    }

    #[test]
    fn the_install_folder_decides_and_the_deepest_one_wins() {
        let list = [
            entry("Suite", "Suite", r#""C:\Program Files\Vendor\remove.exe""#, r"C:\Program Files\Vendor\", ""),
            entry("Editor", "Vendor Editor", r#""C:\Program Files\Vendor\Editor\unins000.exe""#, r"C:\Program Files\Vendor\Editor", ""),
            entry("Other", "Other", r#""C:\Other\unins.exe""#, r"C:\Other", ""),
        ];
        let (e, by) = pick(&list, Some(r"c:\program files\vendor\editor\bin\editor.exe"), "Editor").unwrap();
        assert_eq!((e.key.as_str(), by), ("Editor", "folder"));
        // A folder name that merely starts the same is not that folder.
        let near = [entry("Ed", "Ed", r#""C:\Apps\Ed\u.exe""#, r"C:\Apps\Ed", "")];
        assert_eq!(pick(&near, Some(r"c:\apps\editor\editor.exe"), "Editor"), None);
    }

    #[test]
    fn then_the_icon_then_the_uninstallers_folder_then_the_name() {
        let list = [
            entry("A", "Alpha", r#""C:\Common\Setup\alpha-remove.exe""#, "", r#""D:\Games\Alpha\alpha.exe",0"#),
            entry("B", "Beta", r#""D:\Tools\Beta\uninstall.exe" /S"#, "", ""),
            entry("C", "Gamma", r"C:\Windows\System32\rundll32.exe gamma.dll,Remove", "", ""),
        ];
        assert_eq!(pick(&list, Some(r"d:\games\alpha\alpha.exe"), "x").map(|(e, by)| (e.key.as_str(), by)), Some(("A", "icon")));
        assert_eq!(pick(&list, Some(r"d:\tools\beta\bin\beta.exe"), "x").map(|(e, by)| (e.key.as_str(), by)), Some(("B", "uninstaller")));
        assert_eq!(pick(&list, Some(r"e:\elsewhere\gamma.exe"), "gamma").map(|(e, by)| (e.key.as_str(), by)), Some(("C", "name")));
        assert_eq!(pick(&list, None, "Beta").map(|(e, by)| (e.key.as_str(), by)), Some(("B", "name")));
        assert_eq!(pick(&list, Some(r"e:\elsewhere\delta.exe"), "Delta"), None);
    }

    #[test]
    fn shared_folders_and_shared_names_decide_nothing() {
        // An uninstaller in System32 or an install folder of "Program Files" says nothing about a
        // program that happens to live there too.
        let list = [
            entry("Sys", "Sys Tool", r"C:\Windows\System32\tool-remove.exe", r"C:\Windows\System32", ""),
            entry("Pf", "Loose", r#""C:\Program Files\remove.exe""#, r"C:\Program Files", ""),
        ];
        assert_eq!(pick(&list, Some(r"c:\windows\system32\notepad.exe"), "Notepad"), None);
        assert_eq!(pick(&list, Some(r"c:\program files\thing\thing.exe"), "Thing"), None);
        // Two entries of one name: no telling which.
        let twins = [entry("1", "Runtime", "a.exe", "", ""), entry("2", "Runtime", "b.exe", "", "")];
        assert_eq!(pick(&twins, None, "Runtime"), None);
        // A launcher uninstalls every game it holds: its folder says nothing about one of them.
        let steam = [
            entry("Steam App 1", "Game One", r#""D:\Steam\steam.exe" steam://uninstall/1"#, "", ""),
            entry("Steam App 2", "Game Two", r#""D:\Steam\steam.exe" steam://uninstall/2"#, "", ""),
        ];
        assert_eq!(pick(&steam, Some(r"d:\steam\steamapps\common\other\other.exe"), "Other"), None);
        // Two parts of a suite in one folder, the Windows folder, a profile, Common Files.
        let suite = [entry("P1", "Part 1", "a.exe", r"C:\Suite", ""), entry("P2", "Part 2", "b.exe", r"C:\Suite", "")];
        assert_eq!(pick(&suite, Some(r"c:\suite\app.exe"), "App"), None);
        let wide = [
            entry("W", "W", "w.exe", r"C:\Windows\Installer", r"C:\Windows\System32\msiexec.exe"),
            entry("U", "U", "u.exe", r"C:\Users\someone", ""),
            entry("C", "C", "c.exe", r"C:\Program Files\Common Files", ""),
        ];
        assert_eq!(pick(&wide, Some(r"c:\windows\installer\x\tool.exe"), "Tool"), None);
        assert_eq!(pick(&wide, Some(r"c:\windows\system32\msiexec.exe"), "Windows Installer"), None);
        assert_eq!(pick(&wide, Some(r"c:\users\someone\apps\thing.exe"), "Thing"), None);
        // A one-letter or non-ASCII profile name is still just a profile.
        let odd = [entry("O", "O", "o.exe", "C:\\Users\\\u{130}", "")];
        assert_eq!(pick(&odd, Some("c:\\users\\i\u{307}\\apps\\thing.exe"), "Thing"), None);
        assert_eq!(pick(&wide, Some(r"c:\program files\common files\vendor\v.exe"), "V"), None);
    }

    #[test]
    fn packaged_apps_are_told_from_plain_app_ids() {
        assert_eq!(family_of("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe"));
        assert_eq!(family_of("Microsoft.Windows.Explorer"), None);
        assert_eq!(family_of(r"{6D809377-6AF0-444B-8957-A3773F02200E}\App\app.exe"), None);
        assert_eq!(family_of("com.squirrel.app!main"), None);
        assert_eq!(family_of("!App"), None);
    }
}
