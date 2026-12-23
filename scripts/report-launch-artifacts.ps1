#requires -Version 5.1
<#
.SYNOPSIS
Report launch artifacts that mention Rustcluely on this Windows PC.

.DESCRIPTION
Read-only inspection. It lists matching Prefetch files (when readable),
MuiCache entries, UserAssist entries and Run-key values. This report script never
deletes or changes anything; use clean-launch-artifacts.ps1 -Clean explicitly for
opt-in cleanup. AmCache and the USN journal are not touched. Clearing records is
itself auditable.

.PARAMETER AsJson
Write the report as JSON instead of text.
#>
[CmdletBinding()]
param([switch]$AsJson)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$namePattern = '(?i)rustcluely|0xpyai|^(?:HOSTLAUNCHER|HOSTRUNTIME-[0-9a-f]{8}|NATIVEHOST-[0-9a-f]{8}|WINDOWHOST-[0-9a-f]{8}|SESSIONHOST-[0-9a-f]{8})'
$pathPattern = '(?i)rustcluely|0xpyai|[\\/]HostLauncher\.exe|RuntimeHost\\[0-9a-f]{8}-[0-9a-f]{8}\\|RuntimeHost\\app\\HostLauncher'

function Rot13 {
    param([string]$Text)
    $chars = $Text.ToCharArray()
    for ($i = 0; $i -lt $chars.Length; $i++) {
        $code = [int]$chars[$i]
        if ($code -ge 65 -and $code -le 90) { $chars[$i] = [char](65 + (($code - 65 + 13) % 26)) }
        elseif ($code -ge 97 -and $code -le 122) { $chars[$i] = [char](97 + (($code - 97 + 13) % 26)) }
    }
    return -join $chars
}

$prefetch = New-Object System.Collections.Generic.List[string]
$prefetchStatus = 'missing'
$prefetchDir = Join-Path $env:WINDIR 'Prefetch'
if (Test-Path -LiteralPath $prefetchDir) {
    try {
        Get-ChildItem -LiteralPath $prefetchDir -File -ErrorAction Stop |
            Where-Object { $_.Name -match $namePattern } |
            ForEach-Object { $prefetch.Add($_.FullName) }
        $prefetchStatus = 'readable'
    } catch {
        $prefetchStatus = 'requires elevation'
    }
}

$mui = New-Object System.Collections.Generic.List[string]
$muiPath = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache'
if (Test-Path -LiteralPath $muiPath) {
    $props = Get-ItemProperty -LiteralPath $muiPath
    foreach ($prop in $props.PSObject.Properties) {
        if ($prop.Name -match $pathPattern -or [string]$prop.Value -match $pathPattern) {
            $mui.Add("$($prop.Name) = $($prop.Value)")
        }
    }
}

$userAssist = New-Object System.Collections.Generic.List[string]
$uaPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist'
if (Test-Path -LiteralPath $uaPath) {
    foreach ($key in Get-ChildItem -LiteralPath $uaPath -ErrorAction SilentlyContinue) {
        $countPath = Join-Path $key.PSPath 'Count'
        if (-not (Test-Path -LiteralPath $countPath)) { continue }
        $props = Get-ItemProperty -LiteralPath $countPath
        foreach ($prop in $props.PSObject.Properties) {
            $decoded = Rot13 $prop.Name
            if ($decoded -match $pathPattern) {
                $userAssist.Add($decoded)
            }
        }
    }
}

$runKeys = New-Object System.Collections.Generic.List[string]
foreach ($runPath in @(
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Run'
)) {
    if (-not (Test-Path -LiteralPath $runPath)) { continue }
    try {
        $props = Get-ItemProperty -LiteralPath $runPath -ErrorAction Stop
        foreach ($prop in $props.PSObject.Properties) {
            if ($prop.Name -match $pathPattern -or [string]$prop.Value -match $pathPattern) {
                $runKeys.Add("$runPath :: $($prop.Name) = $($prop.Value)")
            }
        }
    } catch { }
}

$report = [pscustomobject]@{
    PrefetchStatus = $prefetchStatus
    Prefetch = $prefetch.ToArray()
    MuiCache = $mui.ToArray()
    UserAssist = $userAssist.ToArray()
    RunKeys = $runKeys.ToArray()
}

if ($AsJson) {
    $report | ConvertTo-Json -Depth 4
    exit 0
}

"Prefetch ($prefetchStatus): $($report.Prefetch.Count)"
$report.Prefetch | ForEach-Object { "  $_" }
"MuiCache matches: $($report.MuiCache.Count)"
$report.MuiCache | ForEach-Object { "  $_" }
"UserAssist matches: $($report.UserAssist.Count)"
$report.UserAssist | ForEach-Object { "  $_" }
"Run-key matches: $($report.RunKeys.Count)"
$report.RunKeys | ForEach-Object { "  $_" }
'This report is read-only. Use clean-launch-artifacts.ps1 -Clean for explicit opt-in cleanup (Run-key entries are reported only).'
