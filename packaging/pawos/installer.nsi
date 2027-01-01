; SPDX-License-Identifier: GPL-3.0-or-later
; The installer PawOS's Setup runs (silently, /S). It also works on Windows 10 and 11.
; makensis -DEXE=<lantern-link-windows.exe> -DLICENSES=<LICENSES.txt> -DTAG=windows-v1.0.0 -DVERSION=1.0.0 -DOUT=<file> installer.nsi (full paths)
Unicode true
!include MUI2.nsh
Name "Lantern Link"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\Lantern Link"
InstallDirRegKey HKLM "Software\Lantern Link" "Folder"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lantern Link"

!define MUI_ICON "..\..\crates\lantern-link-windows\res\lantern-link.ico"
!define MUI_UNICON "..\..\crates\lantern-link-windows\res\lantern-link.ico"
!define MUI_WELCOMEPAGE_TEXT "This puts Lantern Link on your computer: sound, video and files between your own PCs.$\r$\n$\r$\nIf Lantern Link is open, quit it first.$\r$\n$\r$\n$_CLICK"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\lantern-link.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
BrandingText " "

!macro CLOSED un
; An open program can't be replaced or taken away.
Function ${un}StillOpen
  again:
  IfFileExists "$INSTDIR\lantern-link.exe" 0 fine
  ClearErrors
  FileOpen $0 "$INSTDIR\lantern-link.exe" a
  IfErrors 0 closed
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Lantern Link is still open. Please quit it first: right-click its icon beside the clock and pick Quit." /SD IDCANCEL IDRETRY again
  SetErrorLevel 2
  Quit
  closed:
  FileClose $0
  fine:
FunctionEnd
!macroend
!insertmacro CLOSED ""
!insertmacro CLOSED "un."

Section
  SetRegView 64
  SetShellVarContext all
  Call StillOpen
  SetOutPath "$INSTDIR"
  File "/oname=lantern-link.exe" "${EXE}"
  File "${LICENSES}"
  FileOpen $0 "$INSTDIR\SOURCE.txt" w
  FileWrite $0 "Lantern Link is free software under the GNU General Public License, version 3 or later (LICENSES.txt).$\r$\nIts source code: https://github.com/Fett-Ohart/Lantern-Link/tree/${TAG}$\r$\n"
  FileClose $0
  CreateShortcut "$SMPROGRAMS\Lantern Link.lnk" "$INSTDIR\lantern-link.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "Software\Lantern Link" "Folder" "$INSTDIR"
  WriteRegStr HKLM "${KEY}" "DisplayName" "Lantern Link"
  WriteRegStr HKLM "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${KEY}" "Publisher" "Lantern Link contributors"
  WriteRegStr HKLM "${KEY}" "DisplayIcon" "$INSTDIR\lantern-link.exe"
  WriteRegStr HKLM "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKLM "${KEY}" "URLInfoAbout" "https://github.com/Fett-Ohart/Lantern-Link"
  WriteRegDWORD HKLM "${KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetRegView 64
  SetShellVarContext all
  Call un.StillOpen
  Delete "$SMPROGRAMS\Lantern Link.lnk"
  Delete "$INSTDIR\lantern-link.exe"
  Delete "$INSTDIR\LICENSES.txt"
  Delete "$INSTDIR\SOURCE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${KEY}"
  DeleteRegKey HKLM "Software\Lantern Link"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Lantern Link"
SectionEnd
