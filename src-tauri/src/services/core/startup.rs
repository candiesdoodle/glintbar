//! Launch at sign-in through a Task Scheduler logon task instead of the registry Run key.
//!
//! Windows starts Run key entries only after Explorer is up, one after another and after a
//! start-up delay: tens of seconds after sign-in with a few other apps there. A logon task starts
//! at sign-in itself, in parallel with Explorer, so the dock is there when the desktop appears.
//! The task is the user's own (no admin rights needed), runs at normal priority, on battery too,
//! with no time limit. The shell watcher already copes with Explorer's taskbar appearing after
//! the dock (TaskbarCreated).
//!
//! The old Run entry (from tauri-plugin-autostart, earlier versions) is replaced by the task on
//! the next start; the uninstaller deletes the task (bundle/nsis-hooks.nsh).

use std::path::PathBuf;
use std::process::{Command, Output};

use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

use crate::error::{SvcError, SvcResult};

/// Also in the uninstaller hook (src-tauri/windows/nsis-hooks.nsh): keep them the same.
const TASK_NAME: &str = "GlintBar";

fn schtasks(args: &[&str]) -> SvcResult<Output> {
    let mut cmd = Command::new("schtasks.exe");
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    }
    cmd.output().map_err(|e| SvcError::Internal(format!("autostart: could not run schtasks: {e}")))
}

fn exe_path() -> SvcResult<PathBuf> {
    std::env::current_exe().map_err(|e| SvcError::Internal(format!("autostart: no program path: {e}")))
}

/// DOMAIN\user of the signed-in user (the task's trigger and account).
fn user_id() -> SvcResult<String> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.is_empty() {
        return Err(SvcError::Internal("autostart: unknown user name".to_string()));
    }
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    Ok(if domain.is_empty() { user } else { format!("{domain}\\{user}") })
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn task_xml(exe: &str, user: &str) -> String {
    let exe = xml_escape(exe);
    let user = xml_escape(user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts GlintBar when you sign in.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// The task's definition as Windows stores it, None when there is no such task.
fn task_definition() -> Option<String> {
    let out = schtasks(&["/Query", "/TN", TASK_NAME, "/XML"]).ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// True when the task exists and starts this copy of the program.
fn task_is_current(exe: &str) -> bool {
    task_definition().map(|xml| xml.to_lowercase().contains(&xml_escape(exe).to_lowercase())).unwrap_or(false)
}

fn create_task() -> SvcResult<()> {
    let exe = exe_path()?.to_string_lossy().into_owned();
    let xml = task_xml(&exe, &user_id()?);
    // schtasks reads the definition from a file; UTF-16 LE with a byte order mark, as declared.
    let file = std::env::temp_dir().join(format!("glintbar-task-{}.xml", std::process::id()));
    let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&file, &bytes).map_err(|e| SvcError::Io(format!("autostart: {e}")))?;
    let path = file.to_string_lossy().into_owned();
    let result = schtasks(&["/Create", "/TN", TASK_NAME, "/XML", &path, "/F"]);
    let _ = std::fs::remove_file(&file);
    let out = result?;
    if out.status.success() {
        Ok(())
    } else {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(SvcError::Internal(format!("autostart: Windows did not create the start-up task: {why}")))
    }
}

fn delete_task() -> SvcResult<()> {
    if task_definition().is_none() {
        return Ok(());
    }
    let out = schtasks(&["/Delete", "/TN", TASK_NAME, "/F"])?;
    if out.status.success() {
        Ok(())
    } else {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(SvcError::Internal(format!("autostart: Windows did not remove the start-up task: {why}")))
    }
}

/// The old Run entry: on when it exists (an error reads as off).
fn run_entry_enabled(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

fn remove_run_entry(app: &AppHandle) {
    if run_entry_enabled(app) {
        if let Err(e) = app.autolaunch().disable() {
            tracing::warn!("autostart: could not remove the old Run entry: {e}");
        }
    }
}

pub fn is_enabled(app: &AppHandle) -> SvcResult<bool> {
    Ok(task_definition().is_some() || run_entry_enabled(app))
}

pub fn set_enabled(app: &AppHandle, enabled: bool) -> SvcResult<bool> {
    if enabled {
        create_task()?;
        remove_run_entry(app);
    } else {
        delete_task()?;
        remove_run_entry(app);
    }
    is_enabled(app)
}

/// At start, off the main thread: move an old Run entry to the task, and point the task at this
/// copy of the program when it has moved (a reinstall to another folder).
pub fn migrate(app: &AppHandle) {
    let had_run_entry = run_entry_enabled(app);
    let exe = match exe_path() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => return,
    };
    let has_task = task_definition().is_some();
    if !had_run_entry && !has_task {
        return;
    }
    if had_run_entry || !task_is_current(&exe) {
        match create_task() {
            Ok(()) => {
                remove_run_entry(app);
                tracing::info!(from_run_entry = had_run_entry, "autostart: start-up task set (starts at sign-in)");
            }
            // Keep the Run entry: starting late beats not starting.
            Err(e) => tracing::warn!("{e}"),
        }
    }
}
