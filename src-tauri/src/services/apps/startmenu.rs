//! GlintBar Start: what its footer shows about the signed-in user (name and account picture)
//! and the power rows. Opening apps, files and Settings pages goes through `launch`, power and
//! account actions through `quick_menu_run` (winx.rs), so this file only reads.

use serde::Serialize;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ};

use super::winx::{power_items, QuickItem};

const PICTURES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users";
const PROFILES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartAccount {
    /// The name Windows shows (full name where there is one, else the user name).
    pub name: String,
    /// An icon source for apps.icon ("thumb:<path>") of the account picture, if one is set.
    pub picture: Option<String>,
    /// Sleep, Hibernate (when allowed), Shut down, Restart; ids for quick_menu_run.
    pub power: Vec<QuickItem>,
}

fn display_name() -> String {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut len) };
    if ok && len > 0 {
        let name = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    std::env::var("USERNAME").unwrap_or_default()
}

fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return out;
    }
    for i in 0..64u32 {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let r = unsafe { RegEnumKeyExW(key, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
        if r != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    unsafe {
        let _ = RegCloseKey(key);
    }
    out
}

/// The account picture: Windows files it under the user's SID, which is the ProfileList entry
/// whose folder is this user's profile (no token or SID APIs needed).
fn picture() -> Option<String> {
    let profile = std::env::var("USERPROFILE").ok()?.to_lowercase();
    for sid in subkeys(HKEY_LOCAL_MACHINE, PICTURES) {
        if sid.contains(['\\', '/']) {
            continue;
        }
        let home = crate::win::reg_string(HKEY_LOCAL_MACHINE, &format!(r"{PROFILES}\{sid}"), "ProfileImagePath");
        if home.map(|h| h.to_lowercase()) != Some(profile.clone()) {
            continue;
        }
        for value in ["Image192", "Image96", "Image448"] {
            if let Some(path) = crate::win::reg_string(HKEY_LOCAL_MACHINE, &format!(r"{PICTURES}\{sid}"), value) {
                if std::path::Path::new(&path).is_file() {
                    return Some(format!("thumb:{path}"));
                }
            }
        }
    }
    None
}

pub fn account() -> StartAccount {
    let power = power_items().into_iter().filter(|p| p.id != "power:signout").collect();
    StartAccount { name: display_name(), picture: picture(), power }
}
