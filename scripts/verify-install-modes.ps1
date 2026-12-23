#requires -Version 5.1
<#
.SYNOPSIS
Verify normal and /NEUTRAL silent install and uninstall modes for the built NSIS installer.
#>
[CmdletBinding()]
param(
    [string]$InstallerPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$package = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'package.json') | ConvertFrom-Json
$version = [string]$package.version
if (-not $InstallerPath) {
    $InstallerPath = Join-Path $repoRoot "release-artifacts\Rustcluely_${version}_x64-setup.exe"
}
if (-not (Test-Path -LiteralPath $InstallerPath)) {
    throw "Installer not found: $InstallerPath. Run npm run desktop:package first."
}
$InstallerPath = (Resolve-Path -LiteralPath $InstallerPath).Path

$normalDir = Join-Path $env:LOCALAPPDATA 'Rustcluely'
$runtimeRoot = Join-Path $env:LOCALAPPDATA 'RuntimeHost'
$neutralDir = Join-Path $runtimeRoot 'app'
$desktop = [Environment]::GetFolderPath('Desktop')
$startMenuPrograms = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$uninstallRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$normalUninstallKey = "$uninstallRoot\Rustcluely"
$neutralUninstallKey = "$uninstallRoot\UtilityApp"
$neutralShortcut = 'Utility.lnk'
$productShortcut = 'Rustcluely.lnk'

$script:Failures = New-Object System.Collections.Generic.List[string]
$script:Passed = 0

function Check {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        $script:Passed++
        Write-Host "PASS  $Message"
    } else {
        $script:Failures.Add($Message)
        Write-Host "FAIL  $Message"
    }
}

function Get-LnkTarget([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    $shell = New-Object -ComObject WScript.Shell
    try {
        $shortcut = $shell.CreateShortcut($Path)
        return [string]$shortcut.TargetPath
    } finally {
        [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($shell)
    }
}

function Test-PathEquals([string]$Actual, [string]$Expected) {
    if (-not $Actual -or -not $Expected) { return $false }
    return ([string]::Equals($Actual, $Expected, [System.StringComparison]::OrdinalIgnoreCase))
}

function Wait-ForRemoval([string]$Path) {
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        if (-not (Test-Path -LiteralPath $Path)) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return (-not (Test-Path -LiteralPath $Path))
}

function Test-InstallCleanBefore {
    foreach ($path in @($normalDir, $neutralDir)) {
        if (Test-Path -LiteralPath $path) {
            throw "Refusing to overwrite an existing installation folder: $path"
        }
    }
    foreach ($path in @(
        (Join-Path $desktop $productShortcut),
        (Join-Path $startMenuPrograms $productShortcut),
        (Join-Path $startMenuPrograms (Join-Path 'Rustcluely' $productShortcut)),
        (Join-Path $desktop $neutralShortcut),
        (Join-Path $startMenuPrograms $neutralShortcut)
    )) {
        if (Test-Path -LiteralPath $path) {
            throw "Refusing to overwrite an existing shortcut: $path. Uninstall first."
        }
    }
}

$script:normalRan = $false
$script:neutralRan = $false
$script:neutralUpdateRan = $false
try {
    Test-InstallCleanBefore

    Write-Host '--- Normal silent install ---'
    $normalProc = Start-Process -FilePath $InstallerPath -ArgumentList @('/S') -Wait -PassThru
    $script:normalRan = $true
    Check ($normalProc.ExitCode -eq 0) "normal silent installer exits 0 (exit $($normalProc.ExitCode))"
    $normalLauncher = Join-Path $normalDir 'HostLauncher.exe'
    $normalMain = Join-Path $normalDir 'rustcluely.exe'
    Check ((Test-Path -LiteralPath $normalLauncher) -and (Test-Path -LiteralPath $normalMain)) 'normal install contains HostLauncher.exe and rustcluely.exe'
    $normalShortcutTargets = @(
        (Get-LnkTarget (Join-Path $desktop $productShortcut)),
        (Get-LnkTarget (Join-Path $startMenuPrograms $productShortcut))
    )
    Check (@($normalShortcutTargets | Where-Object { Test-PathEquals $_ $normalLauncher }).Count -eq 2) 'normal shortcuts point to HostLauncher.exe'
    $normalMarker = Get-ItemProperty -LiteralPath 'HKCU:\Software\RuntimeHost' -ErrorAction SilentlyContinue
    $normalMarkerOk = $null -ne $normalMarker -and
        ($null -ne $normalMarker.PSObject.Properties['Neutral']) -and $normalMarker.Neutral -eq 0 -and
        ($null -ne $normalMarker.PSObject.Properties['AppDir']) -and (Test-PathEquals ([string]$normalMarker.AppDir) $normalDir)
    Check $normalMarkerOk 'normal install writes marker Neutral=0 and AppDir'
    $normalUninstall = Join-Path $normalDir 'uninstall.exe'
    if (Test-Path -LiteralPath $normalUninstall) {
        $uninstallNormal = Start-Process -FilePath $normalUninstall -ArgumentList @('/S') -Wait -PassThru
        Check ($uninstallNormal.ExitCode -eq 0 -and (Wait-ForRemoval $normalDir)) 'normal uninstall exits 0 and removes install folder'
    } else {
        Check $false 'normal uninstall.exe exists'
    }
    Check (
        (-not (Test-Path -LiteralPath (Join-Path $desktop $productShortcut))) -and
        (-not (Test-Path -LiteralPath (Join-Path $startMenuPrograms $productShortcut))) -and
        (-not (Test-Path -LiteralPath $normalUninstallKey))
    ) 'normal uninstall removes shortcuts and uninstall key'
    Check ((Get-ItemProperty -LiteralPath 'HKCU:\Software\RuntimeHost' -Name AppDir -ErrorAction SilentlyContinue) -eq $null) 'normal uninstall removes marker AppDir value'

    Write-Host '--- Neutral silent install (/NEUTRAL) ---'
    $neutralProc = Start-Process -FilePath $InstallerPath -ArgumentList @('/S', '/NEUTRAL') -Wait -PassThru
    $script:neutralRan = $true
    Check ($neutralProc.ExitCode -eq 0) "neutral silent installer exits 0 (exit $($neutralProc.ExitCode))"
    $neutralLauncher = Join-Path $neutralDir 'HostLauncher.exe'
    Check (Test-Path -LiteralPath $neutralLauncher) "neutral launcher exists under %LOCALAPPDATA%\RuntimeHost\app"
    Check (-not (Test-Path -LiteralPath (Join-Path $neutralDir 'rustcluely.exe'))) 'neutral install has no rustcluely.exe on disk'
    $desktopNeutralTarget = Get-LnkTarget (Join-Path $desktop $neutralShortcut)
    $startNeutralTarget = Get-LnkTarget (Join-Path $startMenuPrograms $neutralShortcut)
    Check ((Test-PathEquals $desktopNeutralTarget $neutralLauncher) -and (Test-PathEquals $startNeutralTarget $neutralLauncher)) 'neutral desktop and Start Menu Utility.lnk shortcuts point to HostLauncher.exe'
    Check (
        (-not (Test-Path -LiteralPath (Join-Path $desktop $productShortcut))) -and
        (-not (Test-Path -LiteralPath (Join-Path $startMenuPrograms $productShortcut))) -and
        (-not (Test-Path -LiteralPath $normalUninstallKey))
    ) 'neutral install has no Rustcluely shortcuts or uninstall key'
    $neutralKeyInfo = if (Test-Path -LiteralPath $neutralUninstallKey) { Get-ItemProperty -LiteralPath $neutralUninstallKey } else { $null }
    Check (
        $null -ne $neutralKeyInfo -and
        $neutralKeyInfo.DisplayName -eq 'UtilityApp' -and
        ([string]$neutralKeyInfo.UninstallString -like '*/NEUTRAL*')
    ) 'neutral uninstall registry entry is UtilityApp and passes /NEUTRAL'
    $neutralEstimatedSize = if ($null -ne $neutralKeyInfo -and $null -ne $neutralKeyInfo.PSObject.Properties['EstimatedSize']) { [int64]$neutralKeyInfo.EstimatedSize } else { 0 }
    Check ($neutralEstimatedSize -gt 0) 'neutral uninstall registry entry has EstimatedSize'

    $runtimeRootExistedBefore = Test-Path -LiteralPath $runtimeRoot
    $neutralUninstall = Join-Path $neutralDir 'uninstall.exe'
    if (Test-Path -LiteralPath $neutralUninstall) {
        # Intentionally omit /NEUTRAL: uninstaller must auto-detect from $INSTDIR.
        $uninstallNeutral = Start-Process -FilePath $neutralUninstall -ArgumentList @('/S') -Wait -PassThru
        Check ($uninstallNeutral.ExitCode -eq 0 -and (Wait-ForRemoval $neutralDir)) 'neutral uninstall without flag removes RuntimeHost\app'
    } else {
        Check $false 'neutral uninstall.exe exists'
    }
    Check (
        (-not (Test-Path -LiteralPath (Join-Path $desktop $neutralShortcut))) -and
        (-not (Test-Path -LiteralPath (Join-Path $startMenuPrograms $neutralShortcut))) -and
        (-not (Test-Path -LiteralPath $neutralUninstallKey)) -and
        (-not (Test-Path -LiteralPath $normalUninstallKey))
    ) 'neutral uninstall removes Utility shortcuts and neutral registry entries'
    Check ((Test-Path -LiteralPath $runtimeRoot) -eq $runtimeRootExistedBefore) 'neutral uninstall preserves the RuntimeHost data folder'
    $script:neutralRan = $false

    Write-Host '--- Neutral updater-mode (/UPDATE) install ---'
    $phase3Proc = Start-Process -FilePath $InstallerPath -ArgumentList @('/S', '/NEUTRAL') -Wait -PassThru
    $script:neutralUpdateRan = $true
    Check ($phase3Proc.ExitCode -eq 0) "phase 3 neutral installer exits 0 (exit $($phase3Proc.ExitCode))"
    # Updater flags without /R so nothing is launched. /NEUTRAL is intentionally omitted.
    $updateProc = Start-Process -FilePath $InstallerPath -ArgumentList @('/S', '/UPDATE', '/P') -Wait -PassThru
    Check ($updateProc.ExitCode -eq 0) "updater flags /S /UPDATE /P exit 0 (exit $($updateProc.ExitCode))"
    $updateLauncher = Join-Path $neutralDir 'HostLauncher.exe'
    Check (Test-Path -LiteralPath $updateLauncher) 'after /UPDATE HostLauncher.exe exists under RuntimeHost\app'
    Check (-not (Test-Path -LiteralPath (Join-Path $neutralDir 'rustcluely.exe'))) 'after /UPDATE RuntimeHost\app has no rustcluely.exe'
    Check (-not (Test-Path -LiteralPath $normalDir)) 'after /UPDATE default branded %LOCALAPPDATA%\Rustcluely folder was not created'
    Check (-not (Test-Path -LiteralPath $normalUninstallKey)) 'after /UPDATE Rustcluely uninstall key does not exist'
    Check (Test-PathEquals (Get-LnkTarget (Join-Path $desktop $neutralShortcut)) $updateLauncher) 'after /UPDATE desktop Utility.lnk still points to HostLauncher.exe'
    $updateUninstall = Join-Path $neutralDir 'uninstall.exe'
    if (Test-Path -LiteralPath $updateUninstall) {
        # Omit /NEUTRAL to test auto-detect after an update pass.
        $uninstallUpdate = Start-Process -FilePath $updateUninstall -ArgumentList @('/S') -Wait -PassThru
        Check ($uninstallUpdate.ExitCode -eq 0 -and (Wait-ForRemoval $neutralDir)) 'post-/UPDATE uninstall without flag exits 0 and removes RuntimeHost\app'
    } else {
        Check $false 'post-/UPDATE uninstall.exe exists'
    }
    Check (
        (-not (Test-Path -LiteralPath (Join-Path $desktop $neutralShortcut))) -and
        (-not (Test-Path -LiteralPath (Join-Path $startMenuPrograms $neutralShortcut))) -and
        (-not (Test-Path -LiteralPath $neutralUninstallKey)) -and
        (-not (Test-Path -LiteralPath $normalUninstallKey))
    ) 'post-/UPDATE uninstall removes shortcuts and uninstall keys'
    Check ((Get-ItemProperty -LiteralPath 'HKCU:\Software\RuntimeHost' -Name AppDir -ErrorAction SilentlyContinue) -eq $null) 'post-/UPDATE uninstall removes neutral marker AppDir'
    Check ((Test-Path -LiteralPath $runtimeRoot) -eq $runtimeRootExistedBefore) 'post-/UPDATE uninstall still preserves the RuntimeHost data folder'
} finally {
    foreach ($entry in @(
        @{ Flag = $script:normalRan; Dir = $normalDir },
        @{ Flag = $script:neutralRan; Dir = $neutralDir },
        @{ Flag = $script:neutralUpdateRan; Dir = $neutralDir }
    )) {
        $uninstaller = Join-Path $entry.Dir 'uninstall.exe'
        if ($entry.Flag -and (Test-Path -LiteralPath $uninstaller)) {
            Start-Process -FilePath $uninstaller -ArgumentList @('/S') -Wait -PassThru | Out-Null
            Wait-ForRemoval $entry.Dir | Out-Null
        }
    }
}

Write-Host "Checks passed: $script:Passed"
Write-Host "Checks failed: $($script:Failures.Count)"
if ($script:Failures.Count -gt 0) { exit 1 }
exit 0
