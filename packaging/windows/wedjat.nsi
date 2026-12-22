; SPDX-License-Identifier: AGPL-3.0-only
; Copyright (C) 2026 Mena Nabil Habib
;
; The Windows installer; see build.sh. It installs for the current user, without administrator
; rights. "/S" installs without questions.

Unicode true
!include "MUI2.nsh"

Name "Wedjat"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Wedjat"
InstallDirRegKey HKCU "Software\Wedjat" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wedjat"
!define MUI_ICON "../../assets/icon/wedjat.ico"
!define MUI_UNICON "../../assets/icon/wedjat.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\wedjat.exe"

!insertmacro MUI_PAGE_LICENSE "../../LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${NUMBERS}.0"
VIAddVersionKey "ProductName" "Wedjat"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Wedjat installer"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Mena Nabil Habib"

Section "Wedjat" Main
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; A running program cannot be replaced.
  ClearErrors
  File "${PROGRAMS}/wedjat.exe"
  IfErrors 0 +3
    MessageBox MB_ICONSTOP "Please close Wedjat, then start the installation again." /SD IDOK
    Abort
  File "${PROGRAMS}/wedjat-cli.exe"
  File "${PROGRAMS}/wedjat-idx.exe"
  File "${PROGRAMS}/wedjat-reader.exe"
  File "${PROGRAMS}/wedjat.dll"
  File "${PROGRAMS}/THIRD-PARTY.txt"
  File "../../bindings/c/wedjat.h"
  File "/oname=LICENSE.txt" "../../LICENSE"
  File "../../README.md"
  File "../../docs/GUIDE.md"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Wedjat" "Folder" "$INSTDIR"
  ; So that "wedjat" can be started from the Run dialog.
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\App Paths\wedjat.exe" "" "$INSTDIR\wedjat.exe"
  CreateShortcut "$SMPROGRAMS\Wedjat.lnk" "$INSTDIR\wedjat.exe"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Wedjat"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Mena Nabil Habib"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\wedjat.exe"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/MenaHabib/wedjat"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
SectionEnd

Section "Text recognition" Recognition
  SetOutPath "$INSTDIR\tesseract"
  File "${PROGRAMS}/tesseract/tesseract.exe"
  File "${PROGRAMS}/tesseract/LICENCES.txt"
  SetOutPath "$INSTDIR\tesseract\tessdata"
  File "${PROGRAMS}/tesseract/tessdata/*.traineddata"
  SetOutPath "$INSTDIR"
SectionEnd

Section "Explorer menu and saved searches" Shell
  nsExec::Exec '"$INSTDIR\wedjat.exe" --install-shell'
  Pop $0
SectionEnd

Section /o "Shortcut on the desktop" Desktop
  CreateShortcut "$DESKTOP\Wedjat.lnk" "$INSTDIR\wedjat.exe"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${Main} "The app and the console tools."
  !insertmacro MUI_DESCRIPTION_TEXT ${Recognition} "Finds text in pictures and scanned PDFs (Tesseract). English, Arabic, French, German and Spanish."
  !insertmacro MUI_DESCRIPTION_TEXT ${Shell} "Search with Wedjat in the menu of folders and drives, and opening of saved searches."
  !insertmacro MUI_DESCRIPTION_TEXT ${Desktop} "Wedjat on the desktop."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  ; Settings and indexes stay, for a later installation.
  nsExec::Exec '"$INSTDIR\wedjat.exe" --uninstall-shell'
  Pop $0
  Delete "$INSTDIR\wedjat.exe"
  Delete "$INSTDIR\wedjat-cli.exe"
  Delete "$INSTDIR\wedjat-idx.exe"
  Delete "$INSTDIR\wedjat-reader.exe"
  Delete "$INSTDIR\wedjat.dll"
  Delete "$INSTDIR\wedjat.h"
  Delete "$INSTDIR\THIRD-PARTY.txt"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\GUIDE.md"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$INSTDIR\tesseract\tesseract.exe"
  Delete "$INSTDIR\tesseract\LICENCES.txt"
  ; Languages that were added stay.
  Delete "$INSTDIR\tesseract\tessdata\eng.traineddata"
  Delete "$INSTDIR\tesseract\tessdata\ara.traineddata"
  Delete "$INSTDIR\tesseract\tessdata\fra.traineddata"
  Delete "$INSTDIR\tesseract\tessdata\deu.traineddata"
  Delete "$INSTDIR\tesseract\tessdata\spa.traineddata"
  RMDir "$INSTDIR\tesseract\tessdata"
  RMDir "$INSTDIR\tesseract"
  ; Only when nothing else is in it.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Wedjat.lnk"
  Delete "$DESKTOP\Wedjat.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\App Paths\wedjat.exe"
  DeleteRegValue HKCU "Software\Wedjat" "Folder"
  DeleteRegKey /ifempty HKCU "Software\Wedjat"
SectionEnd
