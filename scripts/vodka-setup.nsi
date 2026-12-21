; VODKA per-user Windows installer (NSIS 3.x / MUI2)
; Built by scripts\build-release.ps1 with:
;   /DVERSION=x.y.z /DPAYLOAD=<staged-vodka-win64-dir> /DICON=<icon.ico> /DOUTFILE=<VODKA-Setup.exe>
;
; Installs into %LOCALAPPDATA%\VODKA (no admin / UAC required) so VODKA's
; built-in self-updater can update both programs in place. Packages keep the
; names vodka-launcher.exe and vodka.exe, which released updaters look for.

Unicode True

!include "MUI2.nsh"
!include "LogicLib.nsh"

!ifndef VERSION
  !error "VERSION must be defined (/DVERSION=x.y.z)"
!endif
!ifndef PAYLOAD
  !error "PAYLOAD must be defined (/DPAYLOAD=path)"
!endif
!ifndef ICON
  !error "ICON must be defined (/DICON=path)"
!endif
!ifndef OUTFILE
  !error "OUTFILE must be defined (/DOUTFILE=path)"
!endif

!define APP_NAME "FANTAA Launcher"
!define PUBLISHER "FANTAA (fork of VODKA by skuza-oss)"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define APP_KEY "Software\FANTAA"
; The same names as in launcher/src-tauri/src/names.rs.
!define LAUNCHER "FANTAA Launcher.exe"
!define ENGINE "fantaa-engine.exe"

Name "${APP_NAME} ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\${APP_NAME}"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUnInstDetails show

; Modern UI configuration
!define MUI_ABORTWARNING
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_WELCOMEPAGE_TITLE "Install ${APP_NAME} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "This wizard installs ${APP_NAME} and its launcher into your user folder (no administrator rights needed).$\r$\n$\r$\nAfter installation, launch ${APP_NAME} from your Desktop or Start Menu shortcut to set up your files and start playing."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${LAUNCHER}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"
!define MUI_FINISHPAGE_NOAUTOCLOSE

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English"

; Windows refuses to open a running program for writing. Ask before any file
; changes, so an installation is never left half replaced.
!macro WaitUntilClosed FILE
  !define ID ${__LINE__}
  retry_${ID}:
  IfFileExists "$INSTDIR\${FILE}" 0 closed_${ID}
  ClearErrors
  FileOpen $1 "$INSTDIR\${FILE}" a
  IfErrors 0 free_${ID}
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP_NAME} is still running (${FILE}).$\r$\n$\r$\nClose the game and the launcher. If no window is open, end ${FILE} in Task Manager. Then choose Retry." /SD IDCANCEL IDRETRY retry_${ID}
  SetErrorLevel 2
  Abort "${APP_NAME} is still running."
  free_${ID}:
  FileClose $1
  closed_${ID}:
  !undef ID
!macroend

Section "Install" SecInstall
  !insertmacro WaitUntilClosed "${LAUNCHER}"
  !insertmacro WaitUntilClosed "${ENGINE}"
  !insertmacro WaitUntilClosed "vodka-launcher.exe"
  !insertmacro WaitUntilClosed "vodka.exe"

  SetOutPath "$INSTDIR"

  ; Copy only the release payload; never delete user-downloaded runtimes
  ; (dlss, fsr, streamline, D3D12, xess, mfg, mods, bindings.ini) on upgrade.
  File /r /x vodka.exe /x vodka-launcher.exe "${PAYLOAD}\*.*"
  File "/oname=${LAUNCHER}" "${PAYLOAD}\vodka-launcher.exe"
  File "/oname=${ENGINE}" "${PAYLOAD}\vodka.exe"

  ; Earlier versions installed the programs under their packaged names. Remove
  ; those only from our own installation, never from a folder chosen just now.
  ReadRegStr $1 HKCU "${APP_KEY}" "InstallDir"
  ${If} $1 == $INSTDIR
    Delete "$INSTDIR\vodka-launcher.exe"
    Delete "$INSTDIR\vodka-launcher.exe.old"
    Delete "$INSTDIR\vodka.exe"
    Delete "$INSTDIR\${LAUNCHER}.old"
  ${EndIf}

  ; Save install dir for future upgrades
  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"

  ; Write uninstaller and HKCU Add/Remove Programs metadata
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; Size of the files this installer ships, in KB. Measuring $INSTDIR instead
  ; would walk every runtime, mod and cache the user keeps there, which takes
  ; minutes on an upgrade and delays the shortcuts and registry entries below.
  SectionGetSize ${SecInstall} $0

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${LAUNCHER},0"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  ; Start Menu and Desktop shortcuts (WorkingDirectory = $INSTDIR)
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${LAUNCHER}" "" "$INSTDIR\${LAUNCHER}" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall.exe"
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${LAUNCHER}" "" "$INSTDIR\${LAUNCHER}" 0
SectionEnd

Section "Uninstall"
  ; Remove shortcuts
  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  ; Remove only files/folders installed by VODKA (preserve user files if any)
  !include "${UNINSTALL_FILES}"
  Delete "$INSTDIR\${LAUNCHER}"
  Delete "$INSTDIR\${LAUNCHER}.old"
  Delete "$INSTDIR\${ENGINE}"
  Delete "$INSTDIR\.fantaa-install.lock"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR\shader-replace"
  RMDir "$INSTDIR\scripts"
  RMDir "$INSTDIR\linux"
  RMDir "$INSTDIR\licenses"
  RMDir "$INSTDIR"

  ; Clean registry entries
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"
SectionEnd
