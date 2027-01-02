; TaskDeck 的 NSIS 安装包脚本
;
; 由 scripts\pack.ps1 调用，编译期定义全部走命令行：
;   /DVERSION=0.1.0        版本号，写进 ARP 与安装包版本资源
;   /DVER4=0.1.0.0         VIProductVersion 要求的四段数字
;   /DAPPEXE=<绝对路径>    已编译的 taskdeck.exe
;   /DOUTNAME=<绝对路径>   产物 setup.exe 的完整路径
;   /DICON=<绝对路径>      assets\app.ico
;
; 静默安装：setup.exe /S /D=C:\path（/D 必须是最后一个参数且不带引号）。
; 静默卸载：uninstall.exe /S。
;
; 安装布局（程序按 exe 同级找 assets，配置读写 %APPDATA%\TaskDeck\config.json）：
;   %ProgramFiles%\TaskDeck\
;   ├── taskdeck.exe
;   ├── app.ico
;   └── uninstall.exe

Unicode true

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

;--------------------------------------------------------------
; 编译期定义（本地直接 makensis 时给出可用的默认值）
;--------------------------------------------------------------
!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef VER4
  !define VER4 "0.0.0.0"
!endif
!ifndef APPEXE
  !define APPEXE "${__FILEDIR__}\..\..\target\release\taskdeck.exe"
!endif
!ifndef OUTNAME
  !define OUTNAME "${__FILEDIR__}\..\..\dist\TaskDeck-${VERSION}-x64-setup.exe"
!endif
!ifndef ICON
  !define ICON "${__FILEDIR__}\..\..\assets\app.ico"
!endif

!define APPNAME "TaskDeck"
!define APPNAME_CN "任务台"
!define APPID "TaskDeck"
!define EXENAME "taskdeck.exe"
!define PUBLISHER "buyili"
!define HOMEPAGE "https://github.com/buyili/taskdeck"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPID}"

Name "${APPNAME} ${VERSION}"
OutFile "${OUTNAME}"
InstallDir "$PROGRAMFILES64\TaskDeck"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
SetCompressorDictSize 32
SetDatablockOptimize on
CRCCheck on
BrandingText "${APPNAME} ${VERSION}"

Icon "${ICON}"
UninstallIcon "${ICON}"

VIProductVersion "${VER4}"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VER4}"
VIAddVersionKey "FileDescription" "${APPNAME} Setup"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "Copyright (C) ${PUBLISHER}"
VIAddVersionKey "OriginalFilename" "TaskDeck-${VERSION}-x64-setup.exe"

;--------------------------------------------------------------
; 界面
;--------------------------------------------------------------
!define MUI_ABORTWARNING
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXENAME}"
!define MUI_FINISHPAGE_RUN_TEXT "$(FINISH_RUN)"
!define MUI_FINISHPAGE_LINK "$(FINISH_LINK)"
!define MUI_FINISHPAGE_LINK_LOCATION "${HOMEPAGE}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

LangString SEC_MAIN          ${LANG_SIMPCHINESE} "TaskDeck 程序"
LangString SEC_MAIN          ${LANG_ENGLISH}     "TaskDeck program"
LangString SEC_MAIN_DESC     ${LANG_SIMPCHINESE} "安装 taskdeck.exe 与程序图标，并在开始菜单创建快捷方式。"
LangString SEC_MAIN_DESC     ${LANG_ENGLISH}     "Installs taskdeck.exe with its icon and adds a Start Menu shortcut."
LangString SEC_DESKTOP       ${LANG_SIMPCHINESE} "创建桌面快捷方式"
LangString SEC_DESKTOP       ${LANG_ENGLISH}     "Create a desktop shortcut"
LangString SEC_DESKTOP_DESC  ${LANG_SIMPCHINESE} "在桌面放一个 TaskDeck 快捷方式。"
LangString SEC_DESKTOP_DESC  ${LANG_ENGLISH}     "Places a TaskDeck shortcut on the desktop."

LangString FINISH_RUN        ${LANG_SIMPCHINESE} "运行 TaskDeck"
LangString FINISH_RUN        ${LANG_ENGLISH}     "Run TaskDeck"
LangString FINISH_LINK       ${LANG_SIMPCHINESE} "项目主页"
LangString FINISH_LINK       ${LANG_ENGLISH}     "Project homepage"

LangString MSG_RUNNING       ${LANG_SIMPCHINESE} "TaskDeck 正在运行，安装程序需要先关闭它才能覆盖程序文件。$\r$\n$\r$\n继续将强制结束正在运行的 ${EXENAME}（正在执行的构建任务会被中止）。"
LangString MSG_RUNNING       ${LANG_ENGLISH}     "TaskDeck is running. It must be closed before its files can be replaced.$\r$\n$\r$\nContinue to force-close ${EXENAME} (a running build task will be aborted)."
LangString MSG_NOT_X64       ${LANG_SIMPCHINESE} "这个安装包只支持 64 位 Windows。"
LangString MSG_NOT_X64       ${LANG_ENGLISH}     "This installer requires 64-bit Windows."
LangString MSG_KEEP_CONFIG   ${LANG_SIMPCHINESE} "已卸载程序。工程列表等个人配置保留在 %APPDATA%\TaskDeck\config.json，需要彻底清理请手动删除该目录。"
LangString MSG_KEEP_CONFIG   ${LANG_ENGLISH}     "TaskDeck has been removed. Your project list stays in %APPDATA%\TaskDeck\config.json; delete that folder to wipe all settings."

;--------------------------------------------------------------
; 工具函数
;--------------------------------------------------------------
; 程序在跑就关掉它（静默安装时不问）。
; 更新流程里程序点完「退出并安装」会自己退出，所以先等最多约 3 秒让它优雅退干净，
; 等不到才弹警告（交互式）或直接 taskkill（静默安装）。
Function StopRunningApp
  StrCpy $1 0
  ${Do}
    nsExec::ExecToStack 'cmd /c tasklist /FI "IMAGENAME eq ${EXENAME}" /NH | find /I "${EXENAME}"'
    Pop $0 ; 退出码：0 = 还在跑
    ${If} $0 != 0
      ${ExitDo}
    ${EndIf}
    ${If} $1 >= 15
      ${ExitDo}
    ${EndIf}
    Sleep 200
    IntOp $1 $1 + 1
  ${Loop}
  ${If} $0 == 0
    ${IfNot} ${Silent}
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(MSG_RUNNING)" IDOK +2
      Abort
    ${EndIf}
    DetailPrint "结束正在运行的 ${EXENAME}"
    nsExec::Exec 'taskkill /F /IM ${EXENAME}'
    Pop $0
    Sleep 600
  ${EndIf}
FunctionEnd

Function .onInit
  ; 安装包是 32 位进程，寄存器视图要切到 64 位才写到正确位置
  SetRegView 64
  SetShellVarContext all

  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(MSG_NOT_X64)"
    Abort
  ${EndIf}

  ; 升级时沿用上次的安装目录（/D 参数会覆盖这里）
  ReadRegStr $0 HKLM "Software\${APPID}" "InstallDir"
  ${If} $0 != ""
    StrCpy $INSTDIR $0
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
FunctionEnd

;--------------------------------------------------------------
; 安装
;--------------------------------------------------------------
Section "$(SEC_MAIN)" SEC_MAIN
  SectionIn RO ; 必装，不给取消

  Call StopRunningApp

  SetOutPath "$INSTDIR"
  File "${APPEXE}"
  File "/oname=app.ico" "${ICON}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\${EXENAME}" "" "$INSTDIR\${EXENAME}" 0 SW_SHOWNORMAL "" "${APPNAME} — ${APPNAME_CN}"

  ; 卸载信息（ARP）
  WriteRegStr HKLM "Software\${APPID}" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\${APPID}" "Version" "${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "${APPNAME}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${EXENAME},0"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKLM "${UNINST_KEY}" "URLInfoAbout" "${HOMEPAGE}"
  WriteRegStr HKLM "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1

  ; 控制面板里显示的占用大小（KB）
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKLM "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "$(SEC_DESKTOP)" SEC_DESKTOP
  CreateShortcut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\${EXENAME}" "" "$INSTDIR\${EXENAME}" 0 SW_SHOWNORMAL "" "${APPNAME} — ${APPNAME_CN}"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_MAIN} "$(SEC_MAIN_DESC)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} "$(SEC_DESKTOP_DESC)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

;--------------------------------------------------------------
; 卸载
;--------------------------------------------------------------
Section "Uninstall"
  ; 先关程序，否则 exe 删不掉
  nsExec::Exec 'taskkill /F /IM ${EXENAME}'
  Pop $0
  Sleep 400

  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"
  Delete "$DESKTOP\${APPNAME}.lnk"

  Delete "$INSTDIR\${EXENAME}"
  Delete "$INSTDIR\app.ico"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKLM "${UNINST_KEY}"
  DeleteRegKey HKLM "Software\${APPID}"

  ; 资源管理器右键菜单项写在 HKCU，卸载时顺手删掉（没注册过也无害）
  DeleteRegKey HKCU "Software\Classes\*\shell\${APPID}"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\${APPID}"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\${APPID}"

  ; 配置目录属于用户数据，卸载时不动它，只在界面上说明位置
  ${IfNot} ${Silent}
    MessageBox MB_OK|MB_ICONINFORMATION "$(MSG_KEEP_CONFIG)"
  ${EndIf}
SectionEnd
