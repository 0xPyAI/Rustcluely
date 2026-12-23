#requires -Version 5.1
<#
.SYNOPSIS
Delete Rustcluely launch artifacts from Prefetch, MuiCache and UserAssist.

.DESCRIPTION
Interactive and explicit cleanup. Without -Clean nothing is changed: the script
only runs report-launch-artifacts.ps1 and exits 0. With -Clean the script shows a
warning before deleting matching entries. Elevation is required only to delete
Prefetch files; when not elevated, HKCU MuiCache and UserAssist entries are still
cleaned and Prefetch entries are reported as skipped. AmCache and the USN journal
are not changed. Cleanup itself is auditable and can draw more attention than the
entries.

.NOTES
Exit codes with -Clean:
  0 = nothing failed or skipped (or -WhatIf / ShouldProcess declined, or no targets)
  1 = one or more deletions failed verification
  2 = no deletions failed, but Prefetch files were skipped (elevation required)
Exit code without -Clean is always 0 after printing the read-only report.

.PARAMETER Clean
Delete the matching entries. Without this switch the script only lists them.

.EXAMPLE
powershell -File .\scripts\clean-launch-artifacts.ps1

.EXAMPLE
powershell -File .\scripts\clean-launch-artifacts.ps1 -Clean -Confirm:$false
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'High')]
param([switch]$Clean)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$namePattern = '(?i)rustcluely|0xpyai|^(?:HOSTLAUNCHER|HOSTRUNTIME-[0-9a-f]{8}|NATIVEHOST-[0-9a-f]{8}|WINDOWHOST-[0-9a-f]{8}|SESSIONHOST-[0-9a-f]{8})'
$pathPattern = '(?i)rustcluely|0xpyai|[\\/]HostLauncher\.exe|RuntimeHost\\[0-9a-f]{8}-[0-9a-f]{8}\\|RuntimeHost\\app\\HostLauncher'

function Test-Elevated {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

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

function Test-RegistryValueExists {
    param([string]$Path, [string]$Name)
    if (-not (Test-Path -LiteralPath $Path)) { return $false }
    $props = (Get-ItemProperty -LiteralPath $Path -ErrorAction SilentlyContinue).PSObject.Properties.Name
    return ($props -contains $Name)
}

if (-not $Clean) {
    Write-Host 'Read-only mode. Pass -Clean to delete matching entries (elevated PowerShell also cleans Prefetch).'
    & (Join-Path $PSScriptRoot 'report-launch-artifacts.ps1')
    exit 0
}

$prefetchDir = Join-Path $env:WINDIR 'Prefetch'
$prefetchFiles = New-Object System.Collections.Generic.List[string]
if (Test-Path -LiteralPath $prefetchDir) {
    try {
        Get-ChildItem -LiteralPath $prefetchDir -File -ErrorAction Stop |
            Where-Object { $_.Name -match $namePattern } |
            ForEach-Object { $prefetchFiles.Add($_.FullName) }
    } catch { }
}

$muiPath = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache'
$muiNames = New-Object System.Collections.Generic.List[string]
if (Test-Path -LiteralPath $muiPath) {
    $muiProperties = @((Get-ItemProperty -LiteralPath $muiPath).PSObject.Properties |
        Where-Object { $_.Name -match $pathPattern -or [string]$_.Value -match $pathPattern })
    foreach ($prop in $muiProperties) { $muiNames.Add([string]$prop.Name) }
}

$userAssist = New-Object System.Collections.Generic.List[object]
$uaRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist'
if (Test-Path -LiteralPath $uaRoot) {
    foreach ($key in Get-ChildItem -LiteralPath $uaRoot) {
        $countPath = Join-Path $key.PSPath 'Count'
        if (-not (Test-Path -LiteralPath $countPath)) { continue }
        foreach ($prop in (Get-ItemProperty -LiteralPath $countPath).PSObject.Properties) {
            $decoded = Rot13 $prop.Name
            if ($decoded -match $pathPattern) {
                $userAssist.Add([pscustomobject]@{ Path = $countPath; Name = $prop.Name; Display = "$countPath :: $decoded" })
            }
        }
    }
}

$totalTargets = $prefetchFiles.Count + $muiNames.Count + $userAssist.Count
if ($totalTargets -eq 0) {
    Write-Host 'No matching launch artifacts found.'
    exit 0
}

$skippedPrefetch = 0
if ($prefetchFiles.Count -gt 0 -and -not (Test-Elevated)) {
    $skippedPrefetch = $prefetchFiles.Count
    Write-Warning "Skipping $skippedPrefetch Prefetch file(s): deleting Prefetch requires an elevated PowerShell session. HKCU entries are still cleaned."
}

$displayTargets = New-Object System.Collections.Generic.List[string]
if ($skippedPrefetch -eq 0) {
    foreach ($file in $prefetchFiles) { $displayTargets.Add($file) }
}
foreach ($name in $muiNames) { $displayTargets.Add("$muiPath`::$name") }
foreach ($entry in $userAssist) { $displayTargets.Add($entry.Display) }

Write-Warning 'Deleting launch artifacts changes audit records. This action is logged and visible.'
Write-Host "Matching entries to delete: $($displayTargets.Count) (skipped Prefetch: $skippedPrefetch)"
$displayTargets | ForEach-Object { Write-Host "  $_" }

$ran = $false
$removed = 0
$failed = 0
if ($PSCmdlet.ShouldProcess("$($displayTargets.Count) launch artifact entries", 'Delete')) {
    $ran = $true
    if ($skippedPrefetch -eq 0) {
        foreach ($path in $prefetchFiles) {
            Remove-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
            if (Test-Path -LiteralPath $path) { $failed++ } else { $removed++ }
        }
    }
    foreach ($name in $muiNames) {
        Remove-ItemProperty -LiteralPath $muiPath -Name $name -ErrorAction SilentlyContinue
        if (Test-RegistryValueExists -Path $muiPath -Name $name) { $failed++ } else { $removed++ }
    }
    foreach ($entry in $userAssist) {
        Remove-ItemProperty -LiteralPath $entry.Path -Name $entry.Name -ErrorAction SilentlyContinue
        if (Test-RegistryValueExists -Path $entry.Path -Name $entry.Name) { $failed++ } else { $removed++ }
    }
}

if (-not $ran) { exit 0 }

Write-Host "Removed: $removed, Failed: $failed, Skipped (needs elevation): $skippedPrefetch"
if ($failed -gt 0) {
    exit 1
}
if ($skippedPrefetch -gt 0) {
    exit 2
}
Write-Host 'Cleanup complete. AmCache and the USN journal were not changed.'
exit 0
