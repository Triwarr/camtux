; CamTux installer (NSIS). Built by .github/workflows/release.yml:
;   makensis /DVERSION=x.y.z packaging\windows\installer.nsi
; Files to install are staged in packaging\windows\stage\.
; Installs for the current user (no administrator rights needed).

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\CamTux"

Name "CamTux ${VERSION}"
OutFile "CamTux-${VERSION}-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\CamTux"
InstallDirRegKey HKCU "Software\CamTux" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "CamTux ${VERSION}"

!define MUI_ICON "..\..\assets\icons\camtux.ico"
!define MUI_UNICON "..\..\assets\icons\camtux.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\camtux.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start CamTux"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "stage\LICENSE.txt"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "CamTux"
VIAddVersionKey "FileDescription" "CamTux installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Triwar Design. GNU GPL v3 or later"

Var Updating

; Wait until no CamTux runs from $INSTDIR any more; Pop: 1 = it's free.
Function WaitForCamTux
  Pop $R5
  StrCpy $R3 0
  ${If} ${FileExists} "$INSTDIR\camtux.exe"
    ${Do}
      ClearErrors
      FileOpen $R4 "$INSTDIR\camtux.exe" a
      ${IfNot} ${Errors}
        FileClose $R4
        ${ExitDo}
      ${EndIf}
      IntOp $R3 $R3 + 1
      ${If} $R3 > $R5
        Push 0
        Return
      ${EndIf}
      Sleep 250
    ${Loop}
  ${EndIf}
  Push 1
FunctionEnd

Section "CamTux (required)" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; a CamTux that is open can't be replaced: ask, rather than fail halfway
  ${IfNot} ${Silent}
    ${Do}
      Push 2
      Call WaitForCamTux
      Pop $R6
      ${If} $R6 == 1
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "CamTux is still open.$\r$\n$\r$\nSave your work, close CamTux and choose Retry." IDRETRY again
        Abort "CamTux was open: nothing was changed."
      again:
    ${Loop}
  ${EndIf}
  File "stage\camtux.exe"
  File "stage\ffmpeg.exe"
  File "stage\ffprobe.exe"
  File "stage\ffplay.exe"
  File "stage\LICENSE.txt"
  File "stage\FFMPEG-LICENSE.txt"
  File "stage\README.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\CamTux.lnk" "$INSTDIR\camtux.exe"
  WriteRegStr HKCU "Software\CamTux" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "CamTux"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Triwarr"
  WriteRegStr HKCU "${UNINST}" "URLInfoAbout" "https://github.com/Triwarr/camtux"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\camtux.exe"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
SectionEnd

Section "Open .camtux projects with CamTux" SecAssoc
  WriteRegStr HKCU "Software\Classes\.camtux" "" "CamTux.Project"
  WriteRegStr HKCU "Software\Classes\CamTux.Project" "" "CamTux project"
  WriteRegStr HKCU "Software\Classes\CamTux.Project\DefaultIcon" "" "$INSTDIR\camtux.exe,0"
  WriteRegStr HKCU "Software\Classes\CamTux.Project\shell\open\command" "" '"$INSTDIR\camtux.exe" "%1"'
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\CamTux.lnk" "$INSTDIR\camtux.exe"
SectionEnd

; Runs after the others: an update starts CamTux again.
Section "-Restart"
  ${If} $Updating == 1
    ; with the project that was open
    ${If} ${FileExists} "$INSTDIR\reopen.txt"
      FileOpen $R4 "$INSTDIR\reopen.txt" r
      FileReadUTF16LE $R4 $R6
      FileClose $R4
      Delete "$INSTDIR\reopen.txt"
      Exec '"$INSTDIR\camtux.exe" "$R6"'
    ${Else}
      Exec '"$INSTDIR\camtux.exe"'
    ${EndIf}
  ${EndIf}
SectionEnd

; CamTux updates itself with "/S /UPDATE" and then closes: wait for that, and
; leave the user's choices (desktop shortcut, file type) as they are.
Function .onInit
  StrCpy $Updating 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $Updating 1
    ${IfNot} ${FileExists} "$DESKTOP\CamTux.lnk"
      !insertmacro UnselectSection ${SecDesktop}
    ${EndIf}
    ReadRegStr $R2 HKCU "Software\Classes\.camtux" ""
    ${If} $R2 != "CamTux.Project"
      !insertmacro UnselectSection ${SecAssoc}
    ${EndIf}
    ; (InstallDir comes from the registry before this runs)
    Push 120
    Call WaitForCamTux
    Pop $R6
    ${If} $R6 != 1
      ; another CamTux is still open: change nothing, but bring back the one
      ; that closed for this
      Exec '"$INSTDIR\camtux.exe"'
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  Delete "$INSTDIR\camtux.exe"
  Delete "$INSTDIR\ffmpeg.exe"
  Delete "$INSTDIR\ffprobe.exe"
  Delete "$INSTDIR\ffplay.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\FFMPEG-LICENSE.txt"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\CamTux.lnk"
  Delete "$DESKTOP\CamTux.lnk"
  ReadRegStr $0 HKCU "Software\Classes\.camtux" ""
  StrCmp $0 "CamTux.Project" 0 +2
    DeleteRegKey HKCU "Software\Classes\.camtux"
  DeleteRegKey HKCU "Software\Classes\CamTux.Project"
  DeleteRegKey HKCU "${UNINST}"
  DeleteRegKey HKCU "Software\CamTux"
  ; preview copies and other files CamTux can make again (not settings,
  ; recordings or projects)
  RMDir /r "$LOCALAPPDATA\camtux\proxies"
  RMDir /r "$LOCALAPPDATA\camtux\clicks"
  Delete "$LOCALAPPDATA\camtux\*.peaks"
  Delete "$LOCALAPPDATA\camtux\CamTux-*-setup.exe"
SectionEnd
