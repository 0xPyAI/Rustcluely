; Rustcluely NSIS installer hooks

; `npm run fetch:sherpa-onnx` puts the 2 runtime DLLs into src-tauri\sherpa-onnx, outside the cargo
; target folder. The path is read here, when the installer script includes this file: inside a
; macro, ${__FILEDIR__} is the folder of the script that inserts the macro.
!define RUSTCLUELY_SHERPA_DIR "${__FILEDIR__}\..\sherpa-onnx"
!define RUSTCLUELY_LAUNCHER_FILE "${__FILEDIR__}\..\target\release\HostLauncher.exe"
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

!macro NSIS_HOOK_PREFINISHPAGE
  ; The finish page creates the interactive desktop shortcut after POSTINSTALL.
  ; Wrap the generated creator and move the shortcut to the neutral launcher.
  !undef MUI_FINISHPAGE_SHOWREADME_FUNCTION
  !define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcutNeutral
  Function CreateOrUpdateDesktopShortcutNeutral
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
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Remove the Nemotron runtime and neutral launcher, then the install folder if it is now empty.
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
!macroend
