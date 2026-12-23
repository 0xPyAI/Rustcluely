; Rustcluely NSIS installer hooks

; `npm run fetch:sherpa-onnx` puts the 2 runtime DLLs into src-tauri\sherpa-onnx, outside the cargo
; target folder. The path is read here, when the installer script includes this file: inside a
; macro, ${__FILEDIR__} is the folder of the script that inserts the macro.
!define RUSTCLUELY_SHERPA_DIR "${__FILEDIR__}\..\sherpa-onnx"
!define RUSTCLUELY_LAUNCHER_FILE "${__FILEDIR__}\..\target\release\HostLauncher.exe"
!define RUSTCLUELY_NEUTRAL_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\UtilityApp"
!define RUSTCLUELY_NEUTRAL_SHORTCUT "Utility"
!if ! /FileExists "${RUSTCLUELY_SHERPA_DIR}\sherpa-onnx-c-api.dll"
  !error "sherpa-onnx-c-api.dll is missing in ${RUSTCLUELY_SHERPA_DIR}. Run: npm run fetch:sherpa-onnx"
!endif
!if ! /FileExists "${RUSTCLUELY_SHERPA_DIR}\onnxruntime.dll"
  !error "onnxruntime.dll is missing in ${RUSTCLUELY_SHERPA_DIR}. Run: npm run fetch:sherpa-onnx"
!endif
!if ! /FileExists "${RUSTCLUELY_SHERPA_DIR}\onnxruntime-ThirdPartyNotices.txt"
  !error "The license texts are missing in ${RUSTCLUELY_SHERPA_DIR}. Run: npm run fetch:sherpa-onnx"
!endif
!if ! /FileExists "${RUSTCLUELY_LAUNCHER_FILE}"
  !error "HostLauncher.exe is missing in ${RUSTCLUELY_LAUNCHER_FILE}. Run: npm run desktop:build"
!endif

; Optional neutral install mode: run the setup executable with /NEUTRAL.
; Installs under %LOCALAPPDATA%\RuntimeHost\app with only HostLauncher.exe and
; Utility.lnk shortcuts, and writes a UtilityApp uninstall entry. Detection also
; uses $INSTDIR so `uninstall.exe` removes neutral files without needing the flag.
Var NeutralMode
Var NeutralCmdArg
Var NeutralPreviousDir

!macro DetectNeutralMode
  StrCpy $NeutralMode 0
  ${GetOptions} $CMDLINE "/NEUTRAL" $NeutralCmdArg
  ${IfNot} ${Errors}
    StrCpy $NeutralMode 1
  ${EndIf}
  ${If} $INSTDIR == "$LOCALAPPDATA\RuntimeHost\app"
    StrCpy $NeutralMode 1
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  StrCpy $NeutralPreviousDir "$INSTDIR"
  !insertmacro DetectNeutralMode
  ${If} $NeutralMode = 1
    StrCpy $INSTDIR "$LOCALAPPDATA\RuntimeHost\app"
    SetOutPath "$INSTDIR"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREFINISHPAGE
  ; The finish page creates the interactive desktop shortcut after POSTINSTALL.
  ; Wrap the generated creator and move the shortcut to the neutral launcher.
  !undef MUI_FINISHPAGE_SHOWREADME_FUNCTION
  !define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcutNeutral
  Function CreateOrUpdateDesktopShortcutNeutral
    !insertmacro DetectNeutralMode
    ${If} $NeutralMode = 1
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
      ${If} $NoShortcutMode <> 1
        CreateShortcut "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe" "" "$INSTDIR\HostLauncher.exe" 0
      ${EndIf}
      Return
    ${EndIf}
    Call CreateOrUpdateDesktopShortcut
    ${If} ${FileExists} "$INSTDIR\HostLauncher.exe"
      !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $ShortcutTargetMatches
      ${If} $ShortcutTargetMatches = 1
        !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\HostLauncher.exe"
      ${EndIf}
    ${EndIf}
  FunctionEnd
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Runtime of the Nemotron offline voice model. The app loads these DLLs only when that model is
  ; used, so it also starts without them. File replaces older copies on an update.
  SetOutPath "$INSTDIR"
  File "${RUSTCLUELY_SHERPA_DIR}\sherpa-onnx-c-api.dll"
  File "${RUSTCLUELY_SHERPA_DIR}\onnxruntime.dll"
  ; Their licenses ask for these texts in every copy.
  File "${RUSTCLUELY_SHERPA_DIR}\sherpa-onnx-LICENSE.txt"
  File "${RUSTCLUELY_SHERPA_DIR}\onnxruntime-LICENSE.txt"
  File "${RUSTCLUELY_SHERPA_DIR}\onnxruntime-ThirdPartyNotices.txt"
  File "${RUSTCLUELY_SHERPA_DIR}\..\samples\LibriSpeech-NOTICE.txt"
  File "${RUSTCLUELY_SHERPA_DIR}\..\..\LICENSE"
  ; Add them to the app size that Windows shows. The installer counted only the exe.
  ${GetSize} "$INSTDIR" "/M=sherpa-onnx-c-api.dll /S=0K /G=0" $1 $2 $3
  ${GetSize} "$INSTDIR" "/M=onnxruntime.dll /S=0K /G=0" $2 $3 $4
  ReadRegDWORD $3 SHCTX "${UNINSTKEY}" "EstimatedSize"
  IntOp $3 $3 + $1
  IntOp $3 $3 + $2
  IntFmt $3 "0x%08X" $3
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" "$3"
  ; Install the prebuilt scrubbed launcher. The beforeBundleCommand hook creates
  ; and optionally signs it before NSIS compiles, so the installed copy can have
  ; a valid Authenticode signature.
  SetOutPath "$INSTDIR"
  File /oname=HostLauncher.exe "${RUSTCLUELY_LAUNCHER_FILE}"
  !insertmacro DetectNeutralMode
  ${If} $NeutralMode = 1
    ; Neutral mode removes the branded executable and branded shortcuts and
    ; leaves only the neutral HostLauncher binary and Utility shortcuts.
    ${If} $NeutralPreviousDir != ""
      ${If} $NeutralPreviousDir != "$LOCALAPPDATA\RuntimeHost\app"
        ${If} $NeutralPreviousDir == "$LOCALAPPDATA\Rustcluely"
          RMDir /r "$LOCALAPPDATA\Rustcluely"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    ${If} ${FileExists} "$INSTDIR\HostLauncher.exe"
      Delete "$INSTDIR\${MAINBINARYNAME}.exe"
      ${If} $NoShortcutMode <> 1
        CreateShortcut "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe" "" "$INSTDIR\HostLauncher.exe" 0
        ${If} ${Silent}
          CreateShortcut "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe" "" "$INSTDIR\HostLauncher.exe" 0
        ${ElseIf} $PassiveMode = 1
          CreateShortcut "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe" "" "$INSTDIR\HostLauncher.exe" 0
        ${EndIf}
      ${EndIf}
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "DisplayName" "UtilityApp"
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "DisplayIcon" '"$INSTDIR\HostLauncher.exe"'
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "DisplayVersion" "${VERSION}"
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "Publisher" "Vendor"
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "UninstallString" '"$INSTDIR\uninstall.exe" /NEUTRAL'
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S /NEUTRAL'
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "MainBinaryName" "HostLauncher.exe"
      WriteRegDWORD SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "NoModify" 1
      WriteRegDWORD SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "NoRepair" 1
      DeleteRegKey SHCTX "${UNINSTKEY}"
      DeleteRegKey HKCU "${MANUPRODUCTKEY}"
      DeleteRegKey /ifempty HKCU "${MANUKEY}"
    ${EndIf}
  ${Else}
    ${If} ${FileExists} "$INSTDIR\HostLauncher.exe"
      !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $ShortcutTargetMatches
      ${If} $ShortcutTargetMatches = 1
        !insertmacro SetShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\HostLauncher.exe"
      ${EndIf}
      !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $ShortcutTargetMatches
      ${If} $ShortcutTargetMatches = 1
        !insertmacro SetShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\HostLauncher.exe"
      ${EndIf}
      !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $ShortcutTargetMatches
      ${If} $ShortcutTargetMatches = 1
        !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\HostLauncher.exe"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Remove the Nemotron runtime and neutral launcher, then shortcuts and
  ; neutral install metadata.
  !insertmacro DetectNeutralMode
  Delete "$INSTDIR\HostLauncher.exe"
  Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
  Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  Delete "$DESKTOP\${PRODUCTNAME}.lnk"
  Delete "$INSTDIR\sherpa-onnx-c-api.dll"
  Delete "$INSTDIR\onnxruntime.dll"
  Delete "$INSTDIR\sherpa-onnx-LICENSE.txt"
  Delete "$INSTDIR\onnxruntime-LICENSE.txt"
  Delete "$INSTDIR\onnxruntime-ThirdPartyNotices.txt"
  Delete "$INSTDIR\LibriSpeech-NOTICE.txt"
  Delete "$INSTDIR\LICENSE"
  RMDir "$INSTDIR"
  ${If} $NeutralMode = 1
    !insertmacro IsShortcutTarget "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      Delete "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
    ${EndIf}
    !insertmacro IsShortcutTarget "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      Delete "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
    ${EndIf}
    DeleteRegKey HKCU "${RUSTCLUELY_NEUTRAL_UNINSTKEY}"
    DeleteRegKey HKCU "${UNINSTKEY}"
    DeleteRegKey HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
    RMDir /r "$INSTDIR"
  ${EndIf}
!macroend
