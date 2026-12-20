#requires -Version 5.1
<#
.SYNOPSIS
Delete Rustcluely launch artifacts from Prefetch, MuiCache and UserAssist.

.DESCRIPTION
Interactive and explicit cleanup. Without -Clean nothing is changed. With
-Clean the script requires an elevated PowerShell session and shows a warning
before deleting matching entries. AmCache and the USN journal are not changed;
clearing those needs broader system tooling. Cleanup itself is auditable and
can draw more attention than the entries.

.PARAMETER Clean
Delete the matching entries. Without this switch the script only lists them.

.EXAMPLE
powershell -File .\scripts\clean-launch-artifacts.ps1
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'High')]
param([switch]$Clean)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$pattern = '(?i)rustcluely|RuntimeHost|HostRuntime|NativeHost|WindowHost|SessionHost|[\\/]HostLauncher\.exe'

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

if (-not $Clean) {
    Write-Host 'Read-only mode. Pass -Clean from an elevated PowerShell to delete matching entries.'
    & (Join-Path $PSScriptRoot 'report-launch-artifacts.ps1')
    exit 0
}

if (-not (Test-Elevated)) {
    throw 'Run this command from an elevated PowerShell session.'
}

$prefetchDir = Join-Path $env:WINDIR 'Prefetch'
$targets = New-Object System.Collections.Generic.List[string]
if (Test-Path -LiteralPath $prefetchDir) {
    Get-ChildItem -LiteralPath $prefetchDir -File |
        Where-Object { $_.Name -match $pattern } |
        ForEach-Object { $targets.Add($_.FullName) }
}

$muiPath = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache'
$muiProperties = @()
if (Test-Path -LiteralPath $muiPath) {
    $muiProperties = @((Get-ItemProperty -LiteralPath $muiPath).PSObject.Properties |
        Where-Object { $_.Name -match $pattern -or [string]$_.Value -match $pattern })
    foreach ($prop in $muiProperties) { $targets.Add("$muiPath`::$($prop.Name)") }
}

$userAssist = New-Object System.Collections.Generic.List[object]
$uaRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist'
if (Test-Path -LiteralPath $uaRoot) {
    foreach ($key in Get-ChildItem -LiteralPath $uaRoot) {
        $countPath = Join-Path $key.PSPath 'Count'
        if (-not (Test-Path -LiteralPath $countPath)) { continue }
        foreach ($prop in (Get-ItemProperty -LiteralPath $countPath).PSObject.Properties) {
            if ((Rot13 $prop.Name) -match $pattern) {
                $userAssist.Add([pscustomobject]@{ Path = $countPath; Name = $prop.Name })
                $targets.Add("$countPath :: $(Rot13 $prop.Name)")
            }
        }
    }
}

Write-Warning 'Deleting launch artifacts changes audit records. This action is logged and visible.'
Write-Host "Matching entries: $($targets.Count)"
$targets | ForEach-Object { Write-Host "  $_" }
if ($targets.Count -eq 0) { exit 0 }

if ($PSCmdlet.ShouldProcess("$($targets.Count) launch artifact entries", 'Delete')) {
    foreach ($path in @($targets | Where-Object { $_ -like "$prefetchDir*" })) {
        Remove-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
    }
    foreach ($prop in $muiProperties) {
        Remove-ItemProperty -LiteralPath $muiPath -Name $prop.Name -ErrorAction SilentlyContinue
    }
    foreach ($entry in $userAssist) {
        Remove-ItemProperty -LiteralPath $entry.Path -Name $entry.Name -ErrorAction SilentlyContinue
    }
    Write-Host 'Cleanup complete. AmCache and the USN journal were not changed.'
}
