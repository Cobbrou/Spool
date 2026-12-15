; Spool's Windows installer (ADR-0014): per user, without administrator
; rights, in %LOCALAPPDATA%\Programs\Spool. The release workflow builds it;
; locally, after tools\fetch-ffmpeg.ps1,
; `cargo build --release -p spoold -p spool-cli`, and building `apps/spool-app`:
;
;   makensis /DVERSION=0.2.0 tools\installer.nsi
;
; which writes target\release\Spool_0.2.0_x64-setup.exe. Uninstalling keeps
; the configuration, the logs and the clips.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

!ifndef VERSION
  !error "Give the version: makensis /DVERSION=X.Y.Z tools\installer.nsi"
!endif

; makensis runs from the script's folder.
!define ROOT ".."
!define BIN "${ROOT}\target\release"
!define APP_BIN "${ROOT}\apps\spool-app\src-tauri\target\release"
!define FFMPEG "${ROOT}\.ffmpeg"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Spool"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define AUMID_KEY "Software\Classes\AppUserModelId\Spool"

!include MUI2.nsh
!include LogicLib.nsh
!include WinMessages.nsh
!include FileFunc.nsh

Name "Spool"
OutFile "${BIN}\Spool_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Spool"
AutoCloseWindow true

!define MUI_ICON "${ROOT}\assets\logo\spool.ico"
!define MUI_UNICON "${ROOT}\assets\logo\spool.ico"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
; The user's language when it is one of these, English otherwise.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "French"

; Running binaries keep their files open.
; ponytail: killed, so a clip being saved at that moment is lost; ask it to
; quit over IPC once it has a command for that.
!macro STOP_SPOOL
  nsExec::Exec 'taskkill /F /IM spool-app.exe'
  Pop $0
  nsExec::Exec 'taskkill /F /IM spoold.exe'
  Pop $0
  Sleep 1000
!macroend

; Adds the install folder to the user's PATH (for `spool`), or with
; KEEP = "" only removes it. PowerShell reads and writes the value
; unexpanded, keeping its %VARIABLES%, and whole: NSIS strings stop at 1024
; characters and would truncate a long PATH. The folder goes through the
; environment, the user's name being free to hold a quote.
!macro SET_PATH KEEP
  System::Call 'kernel32::SetEnvironmentVariable(t "SPOOL_DIR", t "$INSTDIR")'
  nsExec::Exec `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p = @($$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames') -split ';' | Where-Object { $$_ -and $$_ -ne $$env:SPOOL_DIR }) ${KEEP}; $$k.SetValue('Path', $$p -join ';', 'ExpandString')"`
  Pop $0
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=500
!macroend

; Renames an existing executable out of the way before extracting the new one.
; Windows allows renaming a locked or still-exiting .exe (e.g. held by WER or
; antivirus during a silent /S update) where overwriting it in place would fail
; silently and leave a mixed-version install behind.
!macro REPLACE_EXE NAME
  Delete "$INSTDIR\${NAME}.old"
  ${If} ${FileExists} "$INSTDIR\${NAME}"
    Rename "$INSTDIR\${NAME}" "$INSTDIR\${NAME}.old"
    Delete /REBOOTOK "$INSTDIR\${NAME}.old"
  ${EndIf}
!macroend

Section
  !insertmacro STOP_SPOOL
  SetOutPath "$INSTDIR"
  ; FFmpeg's DLL names change with its major versions.
  Delete "$INSTDIR\*.dll"
  !insertmacro REPLACE_EXE "spoold.exe"
  File "${BIN}\spoold.exe"
  !insertmacro REPLACE_EXE "spool.exe"
  File "${BIN}\spool.exe"
  !insertmacro REPLACE_EXE "spool-app.exe"
  File "${APP_BIN}\spool-app.exe"
  ; The icon of Spool's toasts (AUMID_KEY below).
  File /oname=spool.png "${ROOT}\assets\logo\spool-ring-write-head-256px.png"
  ; All FFmpeg libraries spoold and spool-app link against (ADR-0015).
  File "${FFMPEG}\bin\*.dll"
  SetOutPath "$INSTDIR\licenses"
  File /oname=Spool.txt "${ROOT}\LICENSE"
  ; FFmpeg's licenses, and where its source is.
  SetOutPath "$INSTDIR\licenses\FFmpeg"
  File "${FFMPEG}\licenses\*"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Spool.lnk" "$INSTDIR\spool-app.exe"
  CreateShortcut "$DESKTOP\Spool.lnk" "$INSTDIR\spool-app.exe"
  ; An update replaces spool-app.exe in place: Explorer keeps showing the
  ; icon it cached for the old file, blank on the taskbar once that one is
  ; gone, until told that icons changed (SHCNE_ASSOCCHANGED, SHCNF_IDLIST).
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  !insertmacro SET_PATH "+ $$env:SPOOL_DIR"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Spool"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\spool-app.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Spool"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/Cobbrou/Spool"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ; spoold registers the app its toasts come from (UX-14); this gives them the logo.
  WriteRegStr HKCU "${AUMID_KEY}" "DisplayName" "Spool"
  WriteRegStr HKCU "${AUMID_KEY}" "IconUri" "$INSTDIR\spool.png"

  ; Start the daemon and open Spool automatically on interactive installs
  ; (1-click install) and when the in-app updater passes /R (ADR-0011).
  IfSilent check_relaunch launch_spool
  check_relaunch:
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/R" $1
    IfErrors skip_launch
  launch_spool:
    Exec '"$INSTDIR\spoold.exe"'
    Exec '"$INSTDIR\spool-app.exe"'
  skip_launch:
SectionEnd

Section "Uninstall"
  !insertmacro STOP_SPOOL
  !insertmacro SET_PATH ""
  ; Written by spoold when it starts at login (UX-07).
  DeleteRegValue HKCU "${RUN_KEY}" "Spool"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${AUMID_KEY}"
  Delete "$SMPROGRAMS\Spool.lnk"
  Delete "$DESKTOP\Spool.lnk"
  Delete "$INSTDIR\spoold.exe"
  Delete "$INSTDIR\spool.exe"
  Delete "$INSTDIR\spool-app.exe"
  Delete "$INSTDIR\spool.png"
  Delete "$INSTDIR\*.dll"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
