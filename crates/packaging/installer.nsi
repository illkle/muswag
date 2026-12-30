Unicode true
RequestExecutionLevel user
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

; Existing per-user identity for com.muswag.desktop. Reuse its location even
; when an earlier installer chose a non-default directory.
!define GUID "84bd3c61-dde2-5bdf-8b98-c9cce0aedb66"
!define APPKEY "Software\${GUID}"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${GUID}"
Name "muswag"
Icon "muswag.ico"
SetCompressor /SOLID lzma
AutoCloseWindow true
ShowInstDetails nevershow

!ifdef REMOVER
; A stock NSIS uninstaller detaches to %TEMP% before running any script.
; Keep the public entry point synchronous so /S reports a locked player.
OutFile "Uninstall muswag.exe"
Caption "Uninstall muswag"
UninstallIcon "muswag.ico"

Section
  StrCpy $INSTDIR "$EXEDIR"
  SetRegView 64
  retry:
    ClearErrors
    Delete "$INSTDIR\muswag.exe"
    ${If} ${Errors}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close muswag before uninstalling." /SD IDCANCEL IDRETRY retry
      SetErrorLevel 1
      Quit
    ${EndIf}

  ; Only deletion of the running uninstaller needs the detached copy.
  ; Never run a pre-existing helper if writing the new one failed.
  ClearErrors
  WriteUninstaller "$INSTDIR\muswag-cleanup.exe"
  IfErrors failed
  Exec '"$INSTDIR\muswag-cleanup.exe" /S'
  IfErrors failed
  Delete "$SMPROGRAMS\muswag.lnk"
  Delete "$DESKTOP\muswag.lnk"
  Delete "$INSTDIR\muswag.ico"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "${APPKEY}"
  Goto done
  failed:
    SetErrorLevel 1
    Abort
  done:
SectionEnd

Section "Uninstall"
  StrCpy $0 100
  retry:
    ClearErrors
    Delete "$INSTDIR\Uninstall muswag.exe"
    ${If} ${Errors}
      Sleep 50
      IntOp $0 $0 - 1
      IntCmp $0 0 done retry retry
    ${EndIf}
  done:
  Delete "$INSTDIR\muswag-cleanup.exe"
  RMDir "$INSTDIR"
SectionEnd

!else
!makensis '-V2 -DREMOVER "${__FILE__}"' = 0
OutFile "muswag-Setup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\@muswagdesktop"

Function .onInit
  ${IfNot} ${RunningX64}
    Abort
  ${EndIf}
  SetRegView 64
  ReadRegStr $0 HKCU "${APPKEY}" "InstallLocation"
  ${If} $0 != ""
    StrCpy $INSTDIR "$0"
  ${EndIf}
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  File "muswag.ico"
  File /oname=muswag.new "muswag.exe"
  ; The updater launches Setup just before exiting. Wait for the old
  ; executable to be released, keeping the installed file intact on error.
  StrCpy $0 100
  retry:
    System::Call 'kernel32::MoveFileExW(w "$INSTDIR\muswag.new", w "$INSTDIR\muswag.exe", i 1)i.r1'
    ${If} $1 == 0
      Sleep 100
      IntOp $0 $0 - 1
      IntCmp $0 0 failed retry retry
    ${EndIf}
    Goto installed
  failed:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close muswag before updating." /SD IDCANCEL IDRETRY retryInstall
    Delete "$INSTDIR\muswag.new"
    SetErrorLevel 1
    Abort
  retryInstall:
    StrCpy $0 100
    Goto retry
  installed:
  File "Uninstall muswag.exe"
  WriteRegStr HKCU "${APPKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "muswag"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "illkle"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\muswag.ico"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall muswag.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall muswag.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  CreateShortcut "$SMPROGRAMS\muswag.lnk" "$INSTDIR\muswag.exe" "" "$INSTDIR\muswag.ico"
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "--updated" $1
  ${If} ${Errors}
    CreateShortcut "$DESKTOP\muswag.lnk" "$INSTDIR\muswag.exe" "" "$INSTDIR\muswag.ico"
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "--force-run" $1
  ${IfNot} ${Errors}
  ${OrIfNot} ${Silent}
    Exec '"$INSTDIR\muswag.exe"'
  ${EndIf}
SectionEnd

!endif
