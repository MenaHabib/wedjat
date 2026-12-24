; SPDX-License-Identifier: AGPL-3.0-only
; Copyright (C) 2026 Mena Nabil Habib
;
; The Windows installer; see build.sh. It installs for the current user, without administrator
; rights. "/S" installs without questions. "/UPDATE" is for Wedjat itself: it waits until Wedjat is
; closed, renews what is installed without questions, and starts Wedjat again.

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

Var Update
; How often to look, twice a second, whether a program has ended.
Var Tries

; Goes on when a program of Wedjat can be replaced, or stops before anything is changed.
!macro WaitFor PROGRAM
  Push "$INSTDIR\${PROGRAM}"
  Call WaitUntilClosed
!macroend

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
  ; A running program cannot be replaced.
  !insertmacro WaitFor "wedjat.exe"
  !insertmacro WaitFor "wedjat-cli.exe"
  !insertmacro WaitFor "wedjat-idx.exe"
  !insertmacro WaitFor "wedjat-reader.exe"
  !insertmacro WaitFor "wedjat.dll"
  SetOutPath "$INSTDIR"
  ClearErrors
  File "${PROGRAMS}/wedjat.exe"
  File "${PROGRAMS}/wedjat-cli.exe"
  File "${PROGRAMS}/wedjat-idx.exe"
  File "${PROGRAMS}/wedjat-reader.exe"
  File "${PROGRAMS}/wedjat.dll"
  File "${PROGRAMS}/THIRD-PARTY.txt"
  File "../../bindings/c/wedjat.h"
  File "/oname=LICENSE.txt" "../../LICENSE"
  File "../../README.md"
  File "../../docs/GUIDE.md"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "Some files could not be written. Please start the installation again." /SD IDOK
    Call StartAfterFailure
    Abort
  ${EndIf}
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Wedjat" "Folder" "$INSTDIR"
  ; So that "wedjat" can be started from the Run dialog.
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\App Paths\wedjat.exe" "" "$INSTDIR\wedjat.exe"
  ; An update keeps the entry, which can hold the user's keys for it.
  ${IfNot} ${FileExists} "$SMPROGRAMS\Wedjat.lnk"
  ${OrIf} $Update == 0
    CreateShortcut "$SMPROGRAMS\Wedjat.lnk" "$INSTDIR\wedjat.exe"
  ${EndIf}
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

Function .onInit
  StrCpy $Update 0
  StrCpy $Tries 1
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Update 1
    StrCpy $Tries 60
    SetSilent silent
    ; Parts that were left out stay out.
    ${IfNot} ${FileExists} "$INSTDIR\tesseract\tesseract.exe"
      !insertmacro UnselectSection ${Recognition}
    ${EndIf}
    ReadRegStr $0 HKCU "Software\Classes\Directory\shell\Wedjat" ""
    ${If} $0 == ""
      !insertmacro UnselectSection ${Shell}
    ${EndIf}
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  ${If} $Update == 1
    Exec '"$INSTDIR\wedjat.exe"'
  ${EndIf}
FunctionEnd

; After an update that was not made, the version that is there goes on.
Function StartAfterFailure
  ${If} $Update == 1
    Exec '"$INSTDIR\wedjat.exe" --update-failed'
  ${EndIf}
FunctionEnd

; Takes the path of a program from the stack.
Function WaitUntilClosed
  Pop $0
  StrCpy $1 0
  ${DoWhile} ${FileExists} "$0"
    ; Windows opens the file of a running program for reading only.
    ClearErrors
    FileOpen $2 "$0" a
    ${IfNot} ${Errors}
      FileClose $2
      ${ExitDo}
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 >= $Tries
      MessageBox MB_ICONSTOP "Please close Wedjat and its console tools, then start the installation again." /SD IDOK
      Call StartAfterFailure
      Abort
    ${EndIf}
    Sleep 500
  ${Loop}
FunctionEnd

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
