; Rustcluely NSIS installer hooks

!include LogicLib.nsh

; `npm run fetch:sherpa-onnx` puts the 2 runtime DLLs into src-tauri\sherpa-onnx, outside the cargo
; target folder. The path is read here, when the installer script includes this file: inside a
; macro, ${__FILEDIR__} is the folder of the script that inserts the macro.
!define RUSTCLUELY_SHERPA_DIR "${__FILEDIR__}\..\sherpa-onnx"
!define RUSTCLUELY_LAUNCHER_FILE "${__FILEDIR__}\..\target\release\HostLauncher.exe"
!define RUSTCLUELY_NEUTRAL_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\UtilityApp"
!define RUSTCLUELY_NEUTRAL_SHORTCUT "Utility"
!define RUSTCLUELY_NEUTRAL_MARKER_KEY "Software\RuntimeHost"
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
; uses $INSTDIR and the Software\RuntimeHost marker so `uninstall.exe` and
; `/UPDATE` work without the /NEUTRAL flag.
Var NeutralMode
Var NeutralCmdArg
Var UpdateCmdArg
Var NeutralPreviousDir
Var NeutralDeleteAppData
Var NeutralOldAppDir
Var NeutralInstallLoc
Var NeutralOldInstDir
Var ShadowOuterHandle
Var ShadowInnerHandle
Var ShadowDirName
Var ShadowExeName
Var ShadowExePath

!macro DetectNeutralMode
  StrCpy $NeutralMode 0
  ${GetOptions} $CMDLINE "/NEUTRAL" $NeutralCmdArg
  ${IfNot} ${Errors}
    StrCpy $NeutralMode 1
  ${EndIf}
  ${If} $INSTDIR == "$LOCALAPPDATA\RuntimeHost\app"
    StrCpy $NeutralMode 1
  ${EndIf}
  StrCpy $0 0
  ReadRegDWORD $0 SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "Neutral"
  ${If} $0 = 1
    ReadRegStr $2 SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "AppDir"
    ${If} $2 != ""
    ${AndIf} $INSTDIR == $2
      StrCpy $NeutralMode 1
    ${EndIf}
  ${EndIf}
!macroend

; Close the launcher, the main binary, any previous install dir binary and shadow
; exes in per-launch run folders before files are replaced or deleted. Every
; CheckIfAppIsRunning call sits on its own line so NSIS UniqueID labels are unique.
; Only variables $6+ or custom Vars survive CheckIfAppIsRunning, which clobbers $0-$3.
!macro CheckAppProcesses
  !insertmacro CheckIfAppIsRunning "$INSTDIR\HostLauncher.exe" "${PRODUCTNAME}"
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${If} $NeutralPreviousDir != ""
  ${AndIf} $NeutralPreviousDir != $INSTDIR
    ${If} ${FileExists} "$NeutralPreviousDir\HostLauncher.exe"
      !insertmacro CheckIfAppIsRunning "$NeutralPreviousDir\HostLauncher.exe" "${PRODUCTNAME}"
    ${EndIf}
    ${If} ${FileExists} "$NeutralPreviousDir\${MAINBINARYNAME}.exe"
      !insertmacro CheckIfAppIsRunning "$NeutralPreviousDir\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
    ${EndIf}
  ${EndIf}
  FindFirst $ShadowOuterHandle $ShadowDirName "$LOCALAPPDATA\RuntimeHost\*"
  ${Do}
    ${If} ${Errors}
      ${ExitDo}
    ${EndIf}
    ${If} $ShadowDirName != "."
    ${AndIf} $ShadowDirName != ".."
      FindFirst $ShadowInnerHandle $ShadowExeName "$LOCALAPPDATA\RuntimeHost\$ShadowDirName\*.exe"
      ${Do}
        ${If} ${Errors}
          ${ExitDo}
        ${EndIf}
        ${If} $ShadowExeName != "uninstall.exe"
          StrCpy $ShadowExePath "$LOCALAPPDATA\RuntimeHost\$ShadowDirName\$ShadowExeName"
          !insertmacro CheckIfAppIsRunning "$ShadowExePath" "${PRODUCTNAME}"
        ${EndIf}
        FindNext $ShadowInnerHandle $ShadowExeName
      ${Loop}
      FindClose $ShadowInnerHandle
    ${EndIf}
    FindNext $ShadowOuterHandle $ShadowDirName
  ${Loop}
  FindClose $ShadowOuterHandle
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Tauri's Section Install calls SetOutPath $INSTDIR before PREINSTALL, which can
  ; pre-create the default %LOCALAPPDATA%\Rustcluely directory before /UPDATE resolves
  ; the real marker AppDir. Clean only that empty directory (non-recursive RMDir).
  StrCpy $NeutralOldInstDir "$INSTDIR"
  Delete "$LOCALAPPDATA\RuntimeHost\update-ready.flag"
  ; The updater runs NSIS with /P /UPDATE /R (no /NEUTRAL and no /D=). Restore the
  ; real install dir from the marker so updates overwrite the existing install
  ; (Normal or Neutral) instead of creating %LOCALAPPDATA%\Rustcluely.
  StrCpy $4 0
  ${If} $UpdateMode = 1
    StrCpy $4 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/UPDATE" $UpdateCmdArg
  ${IfNot} ${Errors}
    StrCpy $4 1
  ${EndIf}
  ${If} $4 = 1
    ReadRegStr $5 SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "AppDir"
    ${If} $5 != ""
      ${If} ${FileExists} "$5\uninstall.exe"
      ${OrIf} ${FileExists} "$5\HostLauncher.exe"
        StrCpy $INSTDIR "$5"
        SetOutPath "$INSTDIR"
      ${EndIf}
    ${EndIf}
  ${EndIf}

  ; Capture the resolved previous directory before neutral mode changes $INSTDIR.
  StrCpy $NeutralPreviousDir "$INSTDIR"
  !insertmacro DetectNeutralMode
  ${If} $NeutralMode = 1
    StrCpy $INSTDIR "$LOCALAPPDATA\RuntimeHost\app"
    SetOutPath "$INSTDIR"
  ${EndIf}
  ${If} $NeutralOldInstDir != $INSTDIR
    RMDir "$NeutralOldInstDir"
  ${EndIf}
  !insertmacro CheckAppProcesses
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $NeutralPreviousDir "$INSTDIR"
  ; Capture the app-data checkbox before uninstall steps run. Only delete data
  ; when the user selected it and this is not an update.
  StrCpy $NeutralDeleteAppData 0
  ${If} $DeleteAppDataCheckboxState == 1
  ${AndIf} $UpdateMode <> 1
    StrCpy $NeutralDeleteAppData 1
  ${EndIf}

  !insertmacro CheckAppProcesses

  ; Normal shortcuts point to HostLauncher.exe, which Tauri's uninstall shortcut
  ; cleanup misses (it checks ${MAINBINARYNAME}.exe). Delete shortcuts and empty
  ; Start Menu folder here before Tauri's RMDir runs.
  ${If} $UpdateMode <> 1
    !insertmacro MUI_STARTMENU_GETFOLDER Application $AppStartMenuFolder
    !insertmacro UnpinShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
    Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
    !insertmacro UnpinShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    !insertmacro UnpinShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
    Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    RMDir "$SMPROGRAMS\$AppStartMenuFolder"

    !insertmacro IsShortcutTarget "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
      Delete "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
    ${EndIf}
    !insertmacro IsShortcutTarget "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$INSTDIR\HostLauncher.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
      Delete "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
    ${EndIf}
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

  ; In neutral mode the branded binary was removed, so Run must launch HostLauncher.exe.
  !undef MUI_FINISHPAGE_RUN_FUNCTION
  !define MUI_FINISHPAGE_RUN_FUNCTION RunConfiguredLauncherBinary
  Function RunConfiguredLauncherBinary
    !insertmacro DetectNeutralMode
    ${If} $NeutralMode = 1
      ${If} ${FileExists} "$INSTDIR\HostLauncher.exe"
        nsis_tauri_utils::RunAsUser "$INSTDIR\HostLauncher.exe" ""
      ${EndIf}
    ${Else}
      Call RunMainBinary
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
    ; Remove the legacy branded install folder only when it is proven to be an
    ; app install directory (has uninstall.exe), never a data directory.
    ${If} $NeutralPreviousDir != ""
      ${If} $NeutralPreviousDir != "$LOCALAPPDATA\RuntimeHost\app"
        ${If} $NeutralPreviousDir == "$LOCALAPPDATA\Rustcluely"
          ${If} ${FileExists} "$NeutralPreviousDir\uninstall.exe"
            RMDir /r "$LOCALAPPDATA\Rustcluely"
          ${EndIf}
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
      ReadRegDWORD $4 SHCTX "${UNINSTKEY}" "EstimatedSize"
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
      WriteRegDWORD SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "EstimatedSize" "$4"
      WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "AppDir" "$INSTDIR"
      WriteRegDWORD SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "Neutral" 1
      DeleteRegKey SHCTX "${UNINSTKEY}"
      DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
      DeleteRegKey /ifempty SHCTX "${MANUKEY}"
    ${EndIf}
    ; Marker file read by the pre-update Rust helper so /UPDATE can relaunch
    ; HostLauncher.exe after Tauri's NSIS relaunch (which targets deleted rustcluely.exe).
    FileOpen $0 "$LOCALAPPDATA\RuntimeHost\install-dir.txt" w
    FileWrite $0 "$INSTDIR"
    FileClose $0
    ; Completion signal written LAST in POSTINSTALL for the relaunch helper on /UPDATE.
    ${If} $UpdateMode = 1
      FileOpen $0 "$LOCALAPPDATA\RuntimeHost\update-ready.flag" w
      FileWrite $0 "ready"
      FileClose $0
    ${EndIf}
  ${Else}
    Delete "$LOCALAPPDATA\RuntimeHost\install-dir.txt"
    Delete "$LOCALAPPDATA\RuntimeHost\update-ready.flag"
    ; Record normal install marker and clean stale neutral entries when switching
    ; from a previous neutral install to a normal install.
    ReadRegStr $NeutralOldAppDir SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "AppDir"
    WriteRegStr SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "AppDir" "$INSTDIR"
    WriteRegDWORD SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "Neutral" 0
    ReadRegStr $NeutralInstallLoc SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}" "InstallLocation"
    ${If} $NeutralInstallLoc != ""
    ${OrIf} ${FileExists} "$LOCALAPPDATA\RuntimeHost\app\uninstall.exe"
      ${If} $INSTDIR != "$LOCALAPPDATA\RuntimeHost\app"
        StrCpy $6 "$LOCALAPPDATA\RuntimeHost\app"
        ${If} $NeutralOldAppDir != ""
          StrCpy $6 "$NeutralOldAppDir"
        ${EndIf}
        ${If} $6 != "$INSTDIR"
          !insertmacro IsShortcutTarget "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$6\HostLauncher.exe"
          Pop $ShortcutTargetMatches
          ${If} $ShortcutTargetMatches = 1
            Delete "$SMPROGRAMS\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
          ${EndIf}
          !insertmacro IsShortcutTarget "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk" "$6\HostLauncher.exe"
          Pop $ShortcutTargetMatches
          ${If} $ShortcutTargetMatches = 1
            Delete "$DESKTOP\${RUSTCLUELY_NEUTRAL_SHORTCUT}.lnk"
          ${EndIf}
        ${EndIf}
        DeleteRegKey SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}"
        ${If} $NeutralOldAppDir == "$LOCALAPPDATA\RuntimeHost\app"
          RMDir /r "$LOCALAPPDATA\RuntimeHost\app"
        ${EndIf}
      ${EndIf}
    ${EndIf}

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
  ; Remove the Nemotron runtime and neutral launcher, then remaining install
  ; directory content, registry entries and (when selected) app data.
  ; Shortcut deletions run in PREUNINSTALL before Tauri's cleanup.
  !insertmacro DetectNeutralMode
  Delete "$INSTDIR\HostLauncher.exe"
  Delete "$INSTDIR\sherpa-onnx-c-api.dll"
  Delete "$INSTDIR\onnxruntime.dll"
  Delete "$INSTDIR\sherpa-onnx-LICENSE.txt"
  Delete "$INSTDIR\onnxruntime-LICENSE.txt"
  Delete "$INSTDIR\onnxruntime-ThirdPartyNotices.txt"
  Delete "$INSTDIR\LibriSpeech-NOTICE.txt"
  Delete "$INSTDIR\LICENSE"
  RMDir "$INSTDIR"
  ${If} $NeutralMode = 1
    RMDir /r "$INSTDIR"
  ${EndIf}
  ${If} $UpdateMode <> 1
    RMDir "$SMPROGRAMS\$AppStartMenuFolder"
  ${EndIf}
  DeleteRegKey SHCTX "${RUSTCLUELY_NEUTRAL_UNINSTKEY}"
  DeleteRegKey SHCTX "${UNINSTKEY}"
  DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
  DeleteRegKey /ifempty SHCTX "${MANUKEY}"
  DeleteRegValue SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "AppDir"
  DeleteRegValue SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}" "Neutral"
  DeleteRegKey /ifempty SHCTX "${RUSTCLUELY_NEUTRAL_MARKER_KEY}"
  Delete "$LOCALAPPDATA\RuntimeHost\install-dir.txt"
  Delete "$LOCALAPPDATA\RuntimeHost\update-ready.flag"

  ; Data folders are deleted last so removing %LOCALAPPDATA%\RuntimeHost never
  ; interferes with uninstall steps above. %LOCALAPPDATA%\RuntimeHost is only
  ; touched here when app-data deletion was explicitly requested.
  ${If} $NeutralDeleteAppData = 1
    SetShellVarContext current
    RMDir /r "$APPDATA\RuntimeHost"
    RMDir /r "$LOCALAPPDATA\RuntimeHost"
    RMDir /r "$APPDATA\io.github.0xpyai.rustcluely"
    RMDir /r "$LOCALAPPDATA\io.github.0xpyai.rustcluely"
    RMDir /r "$LOCALAPPDATA\HostLauncher"
  ${EndIf}
!macroend
