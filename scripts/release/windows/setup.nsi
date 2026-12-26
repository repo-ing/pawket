Unicode true
Name "Pawket"
OutFile "${OUTPUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\Pawket"
SetCompressor /SOLID lzma
!ifdef SIGN_UNINSTALLER
  ; cmd /c strips the outer quotes of a line with more than two, so the
  ; hook's path (the build's temp folder, no spaces) stays unquoted.
  !uninstfinalize '${SIGN_UNINSTALLER} "%1"' = 0
!endif
!include "MUI2.nsh"
!define MUI_FINISHPAGE_RUN "$INSTDIR\Start Pawket.cmd"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchPawket
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_LANGUAGE "English"

Function LaunchPawket
  ExecShell "open" "$INSTDIR\Start Pawket.cmd"
FunctionEnd

; An open Pawket holds on to its own files, and it may have no window to close.
; Only the one in this folder: others may be at work for something else.
; This installer is a 32-bit program, so it gets the 32-bit PowerShell, whose
; Get-Process can't tell where a 64-bit program is. Windows itself can.
!macro StopPawket
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -like '*\Programs\Pawket\pawket.exe' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -PassThru | Wait-Process -Timeout 10 }"`
  Pop $0
!macroend

Section
  !insertmacro StopPawket
  SetOutPath "$INSTDIR"
  File "${STAGE}\pawket.exe"
  File "${STAGE}\pawket-quiet.exe"
  File "${STAGE}\Start Pawket.cmd"
  File "${STAGE}\LICENSE"
  SetOutPath "$INSTDIR\media-tools"
  File "${STAGE}\tools\*.exe"
  SetOutPath "$INSTDIR\licenses"
  File "${STAGE}\licenses\*"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Pawket.lnk" "$INSTDIR\Start Pawket.cmd" "" "$INSTDIR\pawket.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Pawket" "DisplayName" "Pawket"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Pawket" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  !insertmacro StopPawket
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Pawket"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Pawket"
  Delete "$SMPROGRAMS\Pawket.lnk"
  Delete "$INSTDIR\media-tools\ffmpeg.exe"
  Delete "$INSTDIR\media-tools\yt-dlp.exe"
  Delete "$INSTDIR\media-tools\deno.exe"
  RMDir "$INSTDIR\media-tools"
  Delete "$INSTDIR\licenses\FFmpeg-GPLv2.txt"
  Delete "$INSTDIR\licenses\FFmpeg-GPLv3.txt"
  Delete "$INSTDIR\licenses\deno.txt"
  Delete "$INSTDIR\licenses\yt-dlp.txt"
  RMDir "$INSTDIR\licenses"
  Delete "$INSTDIR\pawket.exe"
  Delete "$INSTDIR\pawket-quiet.exe"
  Delete "$INSTDIR\Start Pawket.cmd"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Pawket"
SectionEnd
