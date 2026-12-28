; CatPod for Windows: the YoRHa Software installer.
; Welcome -> Folder -> Install -> Finish. Installs for all users to
; C:\Program Files\YoRHa Software\CatPod, adds the CatPod Index service (so
; search reads the NTFS change journal without administrator rights) and a
; logon task that opens CatPod as each user signs in, with no startup delay.
;
;   makensis -DVERSION=1.0.0 -DEXE=..\target\x86_64-pc-windows-gnu\release\CatPod.exe installer\catpod.nsi

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "1.0.0"
!endif
!ifndef EXE
  !define EXE "..\target\x86_64-pc-windows-gnu\release\CatPod.exe"
!endif
!ifndef OUTFILE
  !define OUTFILE "..\dist\CatPod-Windows-Setup.exe"
!endif

!define APP "CatPod"
!define PUBLISHER "YoRHa Software"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\CatPod"
!define APP_KEY "Software\YoRHa Software\CatPod"
!define TASK "YoRHa Software\CatPod"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\YoRHa Software\CatPod"
InstallDirRegKey HKLM "${APP_KEY}" "InstallDir"
RequestExecutionLevel admin
BrandingText "${PUBLISHER}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileDescription" "${APP} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "${PUBLISHER}. GPL v3 or later."

!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!define MUI_ICON "..\res\catpod.ico"
!define MUI_UNICON "..\res\catpod.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "installer-sidebar.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "installer-sidebar.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "installer-header.bmp"
!define MUI_HEADERIMAGE_UNBITMAP "installer-header.bmp"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TEXT "CatPod puts a running cat in your taskbar and finds any file on your PC as you type.$\r$\n$\r$\nPress Ctrl+Alt+Space to search after installing."
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Open CatPod"
!define MUI_FINISHPAGE_RUN_FUNCTION OpenAsUser

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Explorer starts the app, so it runs as the signed-in user, not as administrator.
Function OpenAsUser
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\CatPod.exe"'
FunctionEnd

!macro StopApp
  nsExec::Exec 'taskkill /F /IM CatPod.exe'
  Pop $0
  Sleep 300
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "CatPod needs 64-bit Windows 10 or later."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

; A logon task for every user ("Users" group), limited rights, no delay, normal priority.
Function WriteLogonTask
  FileOpen $0 "$PLUGINSDIR\task.xml" w
  FileWriteWord $0 0xFEFF
  FileWriteUTF16LE $0 '<?xml version="1.0" encoding="UTF-16"?>$\r$\n'
  FileWriteUTF16LE $0 '<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">$\r$\n'
  FileWriteUTF16LE $0 '<RegistrationInfo><Author>${PUBLISHER}</Author><Description>Opens CatPod when you sign in.</Description></RegistrationInfo>$\r$\n'
  FileWriteUTF16LE $0 '<Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>$\r$\n'
  FileWriteUTF16LE $0 '<Principals><Principal id="Author"><GroupId>S-1-5-32-545</GroupId><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>$\r$\n'
  FileWriteUTF16LE $0 '<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><AllowHardTerminate>true</AllowHardTerminate><StartWhenAvailable>false</StartWhenAvailable><IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings><AllowStartOnDemand>true</AllowStartOnDemand><Enabled>true</Enabled><Hidden>false</Hidden><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings>$\r$\n'
  FileWriteUTF16LE $0 '<Actions Context="Author"><Exec><Command>"$INSTDIR\CatPod.exe"</Command><Arguments>--login</Arguments></Exec></Actions>$\r$\n'
  FileWriteUTF16LE $0 '</Task>$\r$\n'
  FileClose $0
  nsExec::ExecToLog 'schtasks /Create /TN "${TASK}" /XML "$PLUGINSDIR\task.xml" /F'
  Pop $0
FunctionEnd

Section "CatPod" Main
  SectionIn RO
  InitPluginsDir
  SetShellVarContext all
  !insertmacro StopApp
  ; Stop the old index service so its file can be replaced.
  IfFileExists "$INSTDIR\CatPod.exe" 0 +3
    nsExec::Exec '"$INSTDIR\CatPod.exe" --uninstall-service'
    Pop $0

  SetOutPath "$INSTDIR"
  File "/oname=CatPod.exe" "${EXE}"
  File "/oname=LICENSE.txt" "..\LICENSE"
  File "/oname=NOTICE.txt" "..\NOTICE"

  nsExec::ExecToLog '"$INSTDIR\CatPod.exe" --install-service'
  Pop $0
  Call WriteLogonTask

  CreateDirectory "$SMPROGRAMS\YoRHa Software"
  CreateShortcut "$SMPROGRAMS\YoRHa Software\CatPod.lnk" "$INSTDIR\CatPod.exe" "" "$INSTDIR\CatPod.exe" 0

  ; "What's Using This" in Explorer's menu, for files and folders.
  WriteRegStr HKLM "Software\Classes\*\shell\CatPod.Locks" "MUIVerb" "What's Using This"
  WriteRegStr HKLM "Software\Classes\*\shell\CatPod.Locks" "Icon" "$INSTDIR\CatPod.exe"
  WriteRegStr HKLM "Software\Classes\*\shell\CatPod.Locks\command" "" '"$INSTDIR\CatPod.exe" --locks "%1"'
  WriteRegStr HKLM "Software\Classes\Directory\shell\CatPod.Locks" "MUIVerb" "What's Using This"
  WriteRegStr HKLM "Software\Classes\Directory\shell\CatPod.Locks" "Icon" "$INSTDIR\CatPod.exe"
  WriteRegStr HKLM "Software\Classes\Directory\shell\CatPod.Locks\command" "" '"$INSTDIR\CatPod.exe" --locks "%1"'

  WriteRegStr HKLM "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegDWORD HKLM "${APP_KEY}" "LogonTask" 1
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\CatPod.exe"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/da3m0nz/CatPod"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "EstimatedSize" 3000
  WriteUninstaller "$INSTDIR\Uninstall.exe"
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  !insertmacro StopApp
  nsExec::Exec '"$INSTDIR\CatPod.exe" --uninstall-service'
  Pop $0
  nsExec::Exec 'schtasks /Delete /TN "${TASK}" /F'
  Pop $0
  Delete "$SMPROGRAMS\YoRHa Software\CatPod.lnk"
  RMDir "$SMPROGRAMS\YoRHa Software"
  Delete "$INSTDIR\CatPod.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\NOTICE.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  RMDir "$PROGRAMFILES64\YoRHa Software"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "CatPod"
  DeleteRegKey HKLM "Software\Classes\*\shell\CatPod.Locks"
  DeleteRegKey HKLM "Software\Classes\Directory\shell\CatPod.Locks"
  ; The Persian label CatPod writes for the signed-in user.
  DeleteRegKey HKCU "Software\Classes\*\shell\CatPod.Locks"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\CatPod.Locks"
  DeleteRegKey HKLM "${APP_KEY}"
  DeleteRegKey HKLM "${UNINSTALL_KEY}"
SectionEnd
