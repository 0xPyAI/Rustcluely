#requires -Version 5.1
<#
.SYNOPSIS
Report launch artifacts that mention Rustcluely on this Windows PC.

.DESCRIPTION
Read-only inspection. It lists matching Prefetch files (when readable),
MuiCache entries, UserAssist entries and Run-key values. It never deletes or
changes anything. Clearing these records needs administrator tools and is
deliberately not automated because cleanup itself is auditable.

.PARAMETER AsJson
Write the report as JSON instead of text.
#>
[CmdletBinding()]
param([switch]$AsJson)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$pattern = '(?i)rustcluely|RuntimeHost|HostRuntime|NativeHost|WindowHost|SessionHost|[\\/]HostLauncher\.exe'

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
            Where-Object { $_.Name -match $pattern } |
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
        if ($prop.Name -match $pattern -or [string]$prop.Value -match $pattern) {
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
            if ($decoded -match $pattern) {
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
            if ($prop.Name -match $pattern -or [string]$prop.Value -match $pattern) {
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
'This report is read-only. Clearing these records needs an explicit administrator procedure.'
