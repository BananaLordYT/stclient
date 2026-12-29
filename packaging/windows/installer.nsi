; STClient Windows installer (NSIS 3, built on Linux by scripts/release.sh).
;
;   makensis -DVERSION=0.7.0 -DEXE=/abs/stclient-gui.exe -DOUT=/abs/Setup.exe "$PWD/packaging/windows/installer.nsi"
;   (give the script by full path: the icon is found relative to it)
;
; Installs for the current user only (no admin prompt) into %LOCALAPPDATA%\Programs\STClient, so the
; launcher can still update itself. Adds a Start menu entry, an optional desktop shortcut and an
; entry in Settings > Apps / Control Panel > Programs with an uninstaller.

Unicode true
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "pass -DVERSION=x.y.z"
!endif
!ifndef EXE
  !error "pass -DEXE=path to stclient-gui.exe"
!endif
!ifndef OUT
  !define OUT "STClient-Windows-Setup-v${VERSION}.exe"
!endif

!define APP "STClient"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\STClient"
!define WEBSITE "https://stclient.run.place"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\STClient"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APP} Setup"
VIAddVersionKey "CompanyName" "${APP}"
VIAddVersionKey "LegalCopyright" "${APP}"

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "${__FILEDIR__}/../../assets/icon.ico"
!define MUI_UNICON "${__FILEDIR__}/../../assets/icon.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC

!define MUI_FINISHPAGE_RUN "$INSTDIR\STClient.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start STClient"
!define MUI_FINISHPAGE_LINK "stclient.run.place"
!define MUI_FINISHPAGE_LINK_LOCATION "${WEBSITE}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "STClient" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; If STClient is running the file is locked; NSIS then shows Retry/Cancel.
  File "/oname=STClient.exe" "${EXE}"
  Delete "$INSTDIR\STClient.exe.old"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateShortCut "$SMPROGRAMS\STClient.lnk" "$INSTDIR\STClient.exe" "" "$INSTDIR\STClient.exe" 0

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\STClient.exe,0"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "${WEBSITE}"
  WriteRegStr HKCU "${UNINST_KEY}" "HelpLink" "https://discord.gg/8AWtK6wBpB"
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortCut "$DESKTOP\STClient.lnk" "$INSTDIR\STClient.exe" "" "$INSTDIR\STClient.exe" 0
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\STClient.exe"
  Delete "$INSTDIR\STClient.exe.old"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\STClient.lnk"
  Delete "$DESKTOP\STClient.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"

  ; Instances, worlds, accounts and settings stay unless the user asks to remove them.
  IfSilent done
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 \
    "Also delete your STClient instances, worlds, screenshots and settings?$\r$\n$\r$\nThis cannot be undone. Choose No to keep them for a later reinstall." \
    IDNO done
  RMDir /r "$APPDATA\STClient"
  RMDir /r "$LOCALAPPDATA\STClient"
  done:
SectionEnd
