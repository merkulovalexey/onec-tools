; Установщик v8tool: makensis -DVERSION=X.Y.Z -DFROM=<каталог с файлами> -DOUT=<setup.exe> setup.nsi
; Ключ /S — без вопросов. Коды выхода: 3 — программа занята, 4 — файлы не записаны, 5 — система не подходит.
; Каталог не выбирается: в Program Files обычный пользователь не подменит программу, которую запускает администратор.
Target amd64-unicode
SetCompressor /SOLID lzma
!include MUI2.nsh
!include LogicLib.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\v8tool"

Name "v8tool"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\v8tool"
RequestExecutionLevel admin
ManifestSupportedOS all
ManifestDPIAware true
AllowSkipFiles off
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "v8tool"
VIAddVersionKey "FileDescription" "Установка v8tool"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT OR Apache-2.0"

!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TEXT "Будет установлена версия ${VERSION}: окно для обновления баз 1С и программа командной строки v8tool.exe.$\r$\n$\r$\nПрежняя версия заменится, настройки сохранятся. Закройте окно «Обновление 1С», если оно открыто."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
; Через Проводник: программа открывается без прав администратора.
!define MUI_FINISHPAGE_RUN "$WINDIR\explorer.exe"
!define MUI_FINISHPAGE_RUN_PARAMETERS "$\"$INSTDIR\v8tool-ui.exe$\""
!define MUI_FINISHPAGE_RUN_TEXT "Открыть программу"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

; Запущенный файл не открывается на запись. Процессы не завершаем: v8tool.exe может обновлять базу.
!macro WaitFree un
Function ${un}IsBusy
  StrCpy $1 0
  ${ForEach} $2 1 10 + 1
    StrCpy $1 0
    ${If} ${FileExists} "$INSTDIR\v8tool.exe"
      ClearErrors
      FileOpen $0 "$INSTDIR\v8tool.exe" a
      ${If} ${Errors}
        StrCpy $1 1
      ${Else}
        FileClose $0
      ${EndIf}
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\v8tool-ui.exe"
      ClearErrors
      FileOpen $0 "$INSTDIR\v8tool-ui.exe" a
      ${If} ${Errors}
        StrCpy $1 1
      ${Else}
        FileClose $0
      ${EndIf}
    ${EndIf}
    ${If} $1 = 0
      ${ExitFor}
    ${EndIf}
    Sleep 500
  ${Next}
FunctionEnd

Function ${un}EnsureFree
  again:
  Call ${un}IsBusy
  ${If} $1 = 1
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Программа занята: открыто окно «Обновление 1С» или идёт обновление базы.$\r$\n$\r$\nЗакройте окно у всех пользователей, дождитесь конца обновления и нажмите «Повтор»." /SD IDCANCEL IDRETRY again
    SetErrorLevel 3
    Quit
  ${EndIf}
FunctionEnd
!macroend
!insertmacro WaitFree ""
!insertmacro WaitFree "un."

Function .onInit
  SetRegView 64
  SetShellVarContext all
  ClearErrors
  ReadRegDWORD $0 HKLM "SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full" "Release"
  ${If} $0 < 394802
    MessageBox MB_OK|MB_ICONSTOP "Нужна Windows 10 или Windows Server 2016 и новее с .NET Framework 4.6.2." /SD IDOK
    SetErrorLevel 5
    Quit
  ${EndIf}
  StrCpy $INSTDIR "$PROGRAMFILES64\v8tool" ; ключ /D не действует
FunctionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
FunctionEnd

Section
  Call EnsureFree
  SetOutPath "$INSTDIR"
  RMDir /r "$INSTDIR\licenses"
  ClearErrors
  File "${FROM}/v8tool.exe"
  File "${FROM}/v8tool-ui.exe"
  File "${FROM}/v8tool-ui.exe.config"
  File "${FROM}/README.md"
  File "${FROM}/LICENSE-MIT"
  File "${FROM}/LICENSE-APACHE"
  File /r "${FROM}/licenses"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  ${If} ${Errors}
    DetailPrint "Файлы не записаны"
    SetErrorLevel 4
    Abort
  ${EndIf}
  CreateShortcut "$SMPROGRAMS\Обновление 1С (v8tool).lnk" "$INSTDIR\v8tool-ui.exe"
  WriteRegStr HKLM "${KEY}" "DisplayName" "v8tool — обновление баз 1С"
  WriteRegStr HKLM "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${KEY}" "DisplayIcon" "$INSTDIR\v8tool-ui.exe"
  WriteRegStr HKLM "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${KEY}" "URLInfoAbout" "https://github.com/merkulovalexey/onec-tools"
  WriteRegStr HKLM "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${KEY}" "NoRepair" 1
SectionEnd

; Настройки, список разрешённых баз и журналы обновлений остаются.
Section "Uninstall"
  Call un.EnsureFree
  Delete "$INSTDIR\v8tool.exe"
  Delete "$INSTDIR\v8tool-ui.exe"
  Delete "$INSTDIR\v8tool-ui.exe.config"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE-MIT"
  Delete "$INSTDIR\LICENSE-APACHE"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Обновление 1С (v8tool).lnk"
  DeleteRegKey HKLM "${KEY}"
SectionEnd
