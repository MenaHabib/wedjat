; SPDX-License-Identifier: AGPL-3.0-only
; Copyright (C) 2026 Mena Nabil Habib
;
; The Windows installer; see build.sh. It installs for everyone on the computer, in Program Files,
; and asks Windows for administrator rights for that. Without them, or with "/CURRENTUSER", it
; installs only for the current user, in their own folder. A copy that is already installed is
; replaced where it is, for the same people; settings, searches and indexes stay. "/S" installs without questions. "/UPDATE" is
; for Wedjat itself: it waits until Wedjat is closed, renews the copy where it is without questions,
; and starts Wedjat again.

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

Var Update
; How often to look, twice a second, whether a program has ended.
Var Tries
; 1: for everyone, in Program Files.
Var AllUsers
; The copies that are installed, for this user and for everyone: their folders and versions.
Var MineDir
Var MineVersion
Var AllDir
Var AllVersion
Var Params
; The folder given with "/D=", if any.
Var Given

; Goes on when a program of Wedjat can be replaced, or stops before anything is changed.
!macro WaitFor PROGRAM
  !insertmacro WaitForIn "$INSTDIR" "${PROGRAM}"
!macroend

!macro WaitForIn FOLDER PROGRAM
  Push "${FOLDER}\${PROGRAM}"
  Call WaitUntilClosed
!macroend

Name "Wedjat"
OutFile "${OUTPUT}"
; No InstallDir: the folder is chosen in .onInit, and so an empty $INSTDIR there means that no
; folder was given with "/D=".
; Rights are asked for only when they are needed (see .onInit), so that Wedjat can start the
; installer for an update like any program.
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Wedjat"
!define MUI_ICON "../../assets/icon/wedjat.ico"
!define MUI_UNICON "../../assets/icon/wedjat.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start Wedjat"
!define MUI_FINISHPAGE_RUN_FUNCTION StartFromFinish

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
  ${If} $Update == 0
    ${If} $AllUsers == 1
    ${AndIf} $AllDir != ""
      Push $AllDir
      Call RemoveCopy
    ${EndIf}
    ${If} $MineDir != ""
      Push $MineDir
      Call RemoveCopy
    ${EndIf}
  ${EndIf}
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
  WriteRegStr SHCTX "Software\Wedjat" "Folder" "$INSTDIR"
  ; So that "wedjat" can be started from the Run dialog.
  WriteRegStr SHCTX "Software\Microsoft\Windows\CurrentVersion\App Paths\wedjat.exe" "" "$INSTDIR\wedjat.exe"
  ; An update keeps the entry, which can hold the user's keys for it.
  ${IfNot} ${FileExists} "$SMPROGRAMS\Wedjat.lnk"
  ${OrIf} $Update == 0
    CreateShortcut "$SMPROGRAMS\Wedjat.lnk" "$INSTDIR\wedjat.exe"
  ${EndIf}
  WriteRegStr SHCTX "${UNINSTALL}" "DisplayName" "Wedjat"
  WriteRegStr SHCTX "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTALL}" "Publisher" "Mena Nabil Habib"
  WriteRegStr SHCTX "${UNINSTALL}" "DisplayIcon" "$INSTDIR\wedjat.exe"
  WriteRegStr SHCTX "${UNINSTALL}" "URLInfoAbout" "https://github.com/MenaHabib/wedjat"
  WriteRegStr SHCTX "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr SHCTX "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD SHCTX "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD SHCTX "${UNINSTALL}" "NoRepair" 1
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
  StrCpy $Given $INSTDIR
  SetRegView 64
  StrCpy $Update 0
  ; A program that was just closed, or a file that a virus scanner reads, is free a little later.
  StrCpy $Tries 20
  ${GetParameters} $Params
  ClearErrors
  ${GetOptions} $Params "/UPDATE" $0
  ${IfNot} ${Errors}
    StrCpy $Update 1
    StrCpy $Tries 60
    SetSilent silent
  ${EndIf}
  Call FindCopies

  ; A copy that is installed is replaced for the same people (only for this user, or for
  ; everyone), unless the user asks otherwise. Without one, for everyone.
  StrCpy $AllUsers 1
  ${If} $MineDir != ""
  ${AndIf} $AllDir == ""
    StrCpy $AllUsers 0
  ${EndIf}
  ${If} $Update == 1
  ${AndIf} $MineDir != ""
    StrCpy $AllUsers 0
  ${EndIf}
  ClearErrors
  ${GetOptions} $Params "/CURRENTUSER" $0
  ${IfNot} ${Errors}
    StrCpy $AllUsers 0
  ${EndIf}
  ClearErrors
  ${GetOptions} $Params "/ALLUSERS" $0
  ${IfNot} ${Errors}
    StrCpy $AllUsers 1
  ${EndIf}

  ${If} $AllUsers == 1
    System::Call "shell32::IsUserAnAdmin()i.r0"
    ${If} $0 = 0
      ClearErrors
      ${GetOptions} $Params "/ELEVATED" $1
      ${If} ${Errors}
        ; Windows asks for the rights, and this copy waits for the one that has them.
        ClearErrors
        ExecShellWait "runas" "$EXEPATH" "/ELEVATED $Params"
        ${IfNot} ${Errors}
          Quit
        ${EndIf}
      ${EndIf}
      ; Without the rights.
      ${If} $Update == 1
        StrCpy $INSTDIR $AllDir
        Call StartAfterFailure
        Quit
      ${EndIf}
      ${If} ${Silent}
        SetErrorLevel 5
        Quit
      ${EndIf}
      ${IfNot} ${Cmd} `MessageBox MB_YESNO|MB_ICONQUESTION "Installing Wedjat for everyone on this computer needs administrator rights.$\n$\nInstall it only for you instead?" IDYES`
        Quit
      ${EndIf}
      StrCpy $AllUsers 0
    ${EndIf}
  ${EndIf}

  ${If} $AllUsers == 1
    SetShellVarContext all
    ; In the folder given, else in that of the copy that is installed, else in Program Files.
    StrCpy $INSTDIR "$PROGRAMFILES64\Wedjat"
    ${If} $AllDir != ""
      StrCpy $INSTDIR $AllDir
    ${EndIf}
  ${Else}
    SetShellVarContext current
    ${If} $AllDir != ""
      MessageBox MB_ICONSTOP "Wedjat $AllVersion is installed for everyone on this computer. To replace it, start the installer again and allow it administrator rights." /SD IDOK
      SetErrorLevel 6
      Quit
    ${EndIf}
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Wedjat"
    ${If} $MineDir != ""
      StrCpy $INSTDIR $MineDir
    ${EndIf}
  ${EndIf}
  ${If} $Given != ""
  ${AndIf} $Update == 0
    StrCpy $INSTDIR $Given
  ${EndIf}

  ${If} $Update == 1
    ; Parts that were left out stay out.
    ${IfNot} ${FileExists} "$INSTDIR\tesseract\tesseract.exe"
      !insertmacro UnselectSection ${Recognition}
    ${EndIf}
    ReadRegStr $0 SHCTX "Software\Classes\Directory\shell\Wedjat" ""
    ${If} $0 == ""
      !insertmacro UnselectSection ${Shell}
    ${EndIf}
  ${Else}
    ; A copy that is there is removed first (see RemoveCopy).
    StrCpy $0 $MineVersion
    StrCpy $1 $MineDir
    ${If} $AllUsers == 1
    ${AndIf} $AllDir != ""
      StrCpy $0 $AllVersion
      StrCpy $1 $AllDir
    ${EndIf}
    ${If} $AllDir$MineDir != ""
    ${AndIfNot} ${Cmd} `MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Wedjat $0 is installed in $1. It will be removed, and then Wedjat ${VERSION} installed.$\n$\nSettings, searches and indexes stay." /SD IDOK IDOK`
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

; The copies that are installed, with their uninstallers.
Function FindCopies
  ReadRegStr $MineDir HKCU "Software\Wedjat" "Folder"
  ReadRegStr $MineVersion HKCU "${UNINSTALL}" "DisplayVersion"
  ${If} $MineDir != ""
  ${AndIfNot} ${FileExists} "$MineDir\uninstall.exe"
    StrCpy $MineDir ""
  ${EndIf}
  ReadRegStr $AllDir HKLM "Software\Wedjat" "Folder"
  ReadRegStr $AllVersion HKLM "${UNINSTALL}" "DisplayVersion"
  ${If} $AllDir != ""
  ${AndIfNot} ${FileExists} "$AllDir\uninstall.exe"
    StrCpy $AllDir ""
  ${EndIf}
FunctionEnd

; Takes the folder of an installed copy from the stack, and removes that copy.
Function RemoveCopy
  Pop $R9
  !insertmacro WaitForIn "$R9" "wedjat.exe"
  !insertmacro WaitForIn "$R9" "wedjat-cli.exe"
  !insertmacro WaitForIn "$R9" "wedjat-idx.exe"
  !insertmacro WaitForIn "$R9" "wedjat-reader.exe"
  !insertmacro WaitForIn "$R9" "wedjat.dll"
  DetailPrint "Removing the copy in $R9"
  ExecWait '"$R9\uninstall.exe" /S _?=$R9' $R8
  ${If} $R8 <> 0
    MessageBox MB_ICONSTOP "The copy of Wedjat in $R9 could not be removed. Please remove it in the settings of Windows, then start the installation again." /SD IDOK
    Abort
  ${EndIf}
  ; Started with "_?=", the uninstaller stays.
  Delete "$R9\uninstall.exe"
  RMDir "$R9"
FunctionEnd

Function .onInstSuccess
  ${If} $Update == 1
    Push ""
    Call StartWedjat
  ${EndIf}
FunctionEnd

Function StartFromFinish
  Push ""
  Call StartWedjat
FunctionEnd

; After an update that was not made, the version that is there goes on.
Function StartAfterFailure
  ${If} $Update == 1
    Push "--update-failed"
    Call StartWedjat
  ${EndIf}
FunctionEnd

; Starts Wedjat with the arguments on the stack, without the rights of the installer.
Function StartWedjat
  Pop $R0
  System::Call "shell32::IsUserAnAdmin()i.r1"
  ${If} $1 = 0
    Exec '"$INSTDIR\wedjat.exe" $R0'
  ${Else}
    ; Explorer starts programs as the user, but takes no arguments: the word goes by the registry.
    ${If} $R0 == "--update-failed"
      WriteRegDWORD HKCU "Software\Wedjat" "UpdateFailed" 1
    ${EndIf}
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\wedjat.exe"'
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
      ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Please close Wedjat and its console tools, then choose Retry." /SD IDCANCEL IDRETRY`
        StrCpy $1 0
        ${Continue}
      ${EndIf}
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

Function un.onInit
  SetRegView 64
  ReadRegStr $0 HKLM "Software\Wedjat" "Folder"
  ${If} $0 != ""
  ${AndIf} $0 == $INSTDIR
    SetShellVarContext all
    System::Call "shell32::IsUserAnAdmin()i.r1"
    ${If} $1 = 0
      ${GetParameters} $2
      ClearErrors
      ${GetOptions} $2 "/ELEVATED" $3
      ${If} ${Errors}
        StrCpy $3 "/ELEVATED"
        ${If} ${Silent}
          StrCpy $3 "/S /ELEVATED"
        ${EndIf}
        ClearErrors
        ExecShellWait "runas" "$EXEPATH" "$3 _?=$INSTDIR"
        ${IfNot} ${Errors}
          Quit
        ${EndIf}
      ${EndIf}
      MessageBox MB_ICONSTOP "Wedjat is installed for everyone on this computer. Only an administrator can remove it." /SD IDOK
      SetErrorLevel 5
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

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
  DeleteRegKey SHCTX "${UNINSTALL}"
  DeleteRegKey SHCTX "Software\Microsoft\Windows\CurrentVersion\App Paths\wedjat.exe"
  DeleteRegValue SHCTX "Software\Wedjat" "Folder"
  DeleteRegKey /ifempty SHCTX "Software\Wedjat"
SectionEnd
