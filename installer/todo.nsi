# -*- coding: utf-8 -*-
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!ifndef APP_VERSION
  !define APP_VERSION "1.0.10"
!endif
!ifndef APP_EXE
  !define APP_EXE "..\target\release\rust-todo.exe"
!endif
!ifndef OUTPUT_DIR
  !define OUTPUT_DIR "..\dist"
!endif
Name "Rust Todo"
!define MUI_ICON "..\assets\todo.ico"
!define MUI_UNICON "..\assets\todo.ico"
OutFile "${OUTPUT_DIR}\RustTodo-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\RustTodo"
InstallDirRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "Rust Todo"
VIAddVersionKey "FileDescription" "Rust Todo Windows Installer"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\rust-todo.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
Function .onInit
 ${IfNot} ${RunningX64}
  MessageBox MB_OK|MB_ICONSTOP "此安装包适用于 64 位 Windows。"
  SetErrorLevel 1
  Quit
 ${EndIf}
FunctionEnd
Section "Rust Todo" Main
 SetShellVarContext current
 SetOutPath "$INSTDIR"
 File "${APP_EXE}"
 WriteUninstaller "$INSTDIR\Uninstall.exe"
 CreateDirectory "$SMPROGRAMS\Rust Todo"
 CreateShortCut "$SMPROGRAMS\Rust Todo\Rust Todo.lnk" "$INSTDIR\rust-todo.exe"
 ; Remove the legacy uninstall shortcut, including a name mangled by the v1.0.0 ANSI parser.
 Delete "$SMPROGRAMS\Rust Todo\* Rust Todo.lnk"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "DisplayName" "Rust Todo"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "DisplayVersion" "${APP_VERSION}"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "InstallLocation" "$INSTDIR"
 WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "NoModify" 1
 WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo" "NoRepair" 1
SectionEnd
Section "Uninstall"
 SetShellVarContext current
 Delete "$INSTDIR\rust-todo.exe"
 Delete "$INSTDIR\Uninstall.exe"
 Delete "$SMPROGRAMS\Rust Todo\Rust Todo.lnk"
 Delete "$SMPROGRAMS\Rust Todo\* Rust Todo.lnk"
 RMDir "$SMPROGRAMS\Rust Todo"
 RMDir "$INSTDIR"
 DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustTodo"
 ; Intentionally preserve %LOCALAPPDATA%\RustTodo\tasks.json.
SectionEnd
