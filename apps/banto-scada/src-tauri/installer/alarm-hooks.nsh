!macro BANTO_SCADA_CHECK_DIRECTORY
  ${If} $INSTDIR != "$PROGRAMFILES64\Banto SCADA"
    DetailPrint "Install only in the standard Banto SCADA Program Files directory."
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

!macro BANTO_ALARM_SERVICE ACTION
  nsExec::ExecToLog '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\alarm-package\alarm-service.ps1" -Action ${ACTION}'
  Pop $0
  ${If} $0 != "0"
    DetailPrint "BantoAlarmServer ${ACTION} failed. Exit: $0. See ProgramData\BantoAlarmServer\logs."
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro BANTO_SCADA_CHECK_DIRECTORY
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro BANTO_ALARM_SERVICE Install
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro BANTO_SCADA_CHECK_DIRECTORY
  !insertmacro BANTO_ALARM_SERVICE Uninstall
!macroend
