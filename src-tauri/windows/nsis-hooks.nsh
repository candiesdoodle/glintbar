; GlintBar installer hooks (bundle.windows.nsis.installerHooks in tauri.conf.json).

; Remove the "start at sign-in" task (services/core/startup.rs, TASK_NAME) with the app.
!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'schtasks.exe /Delete /TN "GlintBar" /F'
!macroend
