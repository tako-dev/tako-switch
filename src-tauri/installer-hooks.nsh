; tauri-plugin-autostart（auto-launch）按 productName 在 HKCU 写入登录自启注册值，
; NSIS 卸载流程默认不清理这些值，卸载后会残留指向已删除 exe 的启动项。
!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Tako Switch"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Tako Switch"
  Delete "$PROFILE\.tako\switch\install-invite.txt"
!macroend

; 邀请下载链接会把 Windows 安装包命名为 Tako-Switch_<版本>_windows-x64-setup_<邀请码>.exe，
; 安装时把安装器自身路径记下来，客户端注册时据此自动填入邀请码。
!macro NSIS_HOOK_POSTINSTALL
  CreateDirectory "$PROFILE\.tako"
  CreateDirectory "$PROFILE\.tako\switch"
  FileOpen $0 "$PROFILE\.tako\switch\install-invite.txt" w
  FileWrite $0 "$EXEPATH"
  FileClose $0
!macroend
