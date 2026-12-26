; Installs for the current user only, without administrator rights.
; makensis -DVERSION=0.1.0 -DPROGRAM=path\tools-slint.exe -DTERMINAL=path\tools.exe -DOUTPUT=path\setup.exe installer.nsi
Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include FileFunc.nsh

!define NAME "Tools Slint"
; The GitHub account that publishes it. If it is signed one day, use the name of the certificate here and in windows.rc.
!define PUBLISHER "confiape"
!define WEBSITE "https://github.com/confiape/tools"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\com.warren.tools.slint"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define APPROVED "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

Name "${NAME}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "Instalador de ${NAME}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "© 2026 ${PUBLISHER}"
VIAddVersionKey "InternalName" "tools-slint-setup"
VIAddVersionKey "OriginalFilename" "tools-slint_${VERSION}_x64-setup.exe"

!define MUI_ICON "..\app\assets\icon.ico"
!define MUI_UNICON "..\app\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\tools-slint.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Spanish"

; Windows does not let a running program be replaced.
!macro WaitUntilClosed FILE MESSAGE
  retry_${FILE}:
  IfFileExists "$INSTDIR\${FILE}.exe" 0 closed_${FILE}
  ClearErrors
  FileOpen $0 "$INSTDIR\${FILE}.exe" a
  IfErrors 0 free_${FILE}
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${MESSAGE}" /SD IDCANCEL IDRETRY retry_${FILE}
  SetErrorLevel 2
  Abort
  free_${FILE}:
  FileClose $0
  closed_${FILE}:
!macroend

Section
  !insertmacro WaitUntilClosed "tools-slint" "${NAME} está abierto. Ciérralo para seguir. Si está en la bandeja, elige Salir en el menú de su icono."
  !insertmacro WaitUntilClosed "tools" "Una terminal está usando tools. Ciérrala para seguir."
  SetOutPath "$INSTDIR"
  File "/oname=tools-slint.exe" "${PROGRAM}"
  File "/oname=tools.exe" "${TERMINAL}"
  File "..\target\LICENCIAS.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\tools-slint.exe"

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\tools-slint.exe"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "${WEBSITE}"
  WriteRegStr HKCU "${UNINSTALL}" "HelpLink" "${WEBSITE}/issues"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
  !insertmacro WaitUntilClosed "tools-slint" "${NAME} está abierto. Ciérralo para seguir. Si está en la bandeja, elige Salir en el menú de su icono."
  !insertmacro WaitUntilClosed "tools" "Una terminal está usando tools. Ciérrala para seguir."
  Delete "$INSTDIR\tools-slint.exe"
  Delete "$INSTDIR\tools.exe"
  Delete "$INSTDIR\LICENCIAS.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  ; Settings and cache of the application.
  RMDir /r "$APPDATA\tools-slint"
  RMDir /r "$LOCALAPPDATA\tools-slint"
  DeleteRegKey HKCU "${UNINSTALL}"
  ; "Iniciar con el sistema", unless it belongs to a portable copy. See autostart.rs.
  ReadRegStr $0 HKCU "${RUN}" "${NAME}"
  ${If} $0 == '"$INSTDIR\tools-slint.exe" --hidden'
    DeleteRegValue HKCU "${RUN}" "${NAME}"
    DeleteRegValue HKCU "${APPROVED}" "${NAME}"
  ${EndIf}
SectionEnd
