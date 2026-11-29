; tauri-plugin-autostart（auto-launch）按 productName 在 HKCU 写入登录自启注册值，
; NSIS 卸载流程默认不清理这些值，卸载后会残留指向已删除 exe 的启动项。
!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Tako Switch"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Tako Switch"
!macroend
