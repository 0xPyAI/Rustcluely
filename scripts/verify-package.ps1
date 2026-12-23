#requires -Version 5.1
<#
.SYNOPSIS
Verify the Windows release-artifacts folder produced by desktop:package.

.DESCRIPTION
Checks the installer and portable ZIP exist, SHA256SUMS.txt matches both
artifacts, the portable ZIP contains HostLauncher.exe with neutral PE metadata
and no product strings. When Authenticode signing variables are present, it
also requires valid signatures on the installer and the portable launcher.
#>
[CmdletBinding()]
param(
    [string]$ArtifactsDir
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$systemModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'
if ((Test-Path -LiteralPath $systemModulePath) -and (($env:PSModulePath -split ';') -notcontains $systemModulePath)) {
    $env:PSModulePath = "$systemModulePath;$env:PSModulePath"
}
$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $ArtifactsDir) { $ArtifactsDir = Join-Path $repoRoot 'release-artifacts' }
. (Join-Path $PSScriptRoot 'windows-signing.ps1')
if (-not (Test-Path -LiteralPath $ArtifactsDir)) {
    throw "Artifacts folder not found: $ArtifactsDir"
}
$ArtifactsDir = (Resolve-Path -LiteralPath $ArtifactsDir).Path
$package = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'package.json') | ConvertFrom-Json
$version = [string]$package.version
$stem = "Rustcluely_${version}_x64"
$installer = "$stem-setup.exe"
$portable = "$stem-portable.zip"
$productPattern = '(?i)rustcluely|0xpyai'
$utf16Pattern = 'R\x00u\x00s\x00t\x00c\x00l\x00u\x00e\x00l\x00y\x00|r\x00u\x00s\x00t\x00c\x00l\x00u\x00e\x00l\x00y\x00|0\x00x\x00[Pp]\x00y\x00[Aa]\x00[Ii]\x00'
$signingConfigured = [bool]($env:RUSTCLUELY_SIGN_PFX -or $env:RUSTCLUELY_SIGN_PFX_BASE64 -or $env:RUSTCLUELY_SIGN_THUMBPRINT)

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

function Get-EntryHash([string]$Name) {
    $line = $script:ChecksumLines | Where-Object { $_ -match ('^\s*[0-9a-fA-F]{64}\s+' + [regex]::Escape($Name) + '\s*$') } | Select-Object -First 1
    if (-not $line) { return $null }
    return ($line.Trim() -split '\s+')[0].ToLowerInvariant()
}

function Get-Sha256Hex {
    param([Parameter(Mandatory = $true)][string]$Path)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        try { $bytes = $sha.ComputeHash($stream) } finally { $stream.Dispose() }
    } finally { $sha.Dispose() }
    return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

function Get-PayloadWithoutCertificateTable {
    param([Parameter(Mandatory = $true)][byte[]]$Bytes)
    if ($Bytes.Length -lt 0x100) { return $Bytes }
    try {
        $pe = [BitConverter]::ToInt32($Bytes, 0x3c)
        if ($pe -le 0 -or $pe + 0x98 -gt $Bytes.Length) { return $Bytes }
        if ([System.Text.Encoding]::ASCII.GetString($Bytes, $pe, 4) -ne "PE`0`0") { return $Bytes }
        $optional = $pe + 24
        $magic = [BitConverter]::ToUInt16($Bytes, $optional)
        $directory = if ($magic -eq 0x20b) { $optional + 112 } elseif ($magic -eq 0x10b) { $optional + 96 } else { 0 }
        if ($directory -le 0 -or $directory + 8 -gt $Bytes.Length) { return $Bytes }
        $certOffset = [BitConverter]::ToUInt32($Bytes, $directory)
        $certSize = [BitConverter]::ToUInt32($Bytes, $directory + 4)
        if ($certOffset -le 0 -or $certSize -le 0 -or ($certOffset + $certSize) -gt $Bytes.Length) { return $Bytes }
        $suffixLength = $Bytes.Length - ($certOffset + $certSize)
        $payload = New-Object byte[] ($Bytes.Length - $certSize)
        [Array]::Copy($Bytes, 0, $payload, 0, $certOffset)
        if ($suffixLength -gt 0) {
            [Array]::Copy($Bytes, ($certOffset + $certSize), $payload, $certOffset, $suffixLength)
        }
        return $payload
    } catch {
        return $Bytes
    }
}

$installerPath = Join-Path $ArtifactsDir $installer
$portablePath = Join-Path $ArtifactsDir $portable
$sumsPath = Join-Path $ArtifactsDir 'SHA256SUMS.txt'

Check (Test-Path -LiteralPath $installerPath) "installer exists ($installer)"
Check (Test-Path -LiteralPath $portablePath) "portable ZIP exists ($portable)"
Check (Test-Path -LiteralPath $sumsPath) 'SHA256SUMS.txt exists'

$script:ChecksumLines = @()
if (Test-Path -LiteralPath $sumsPath) {
    $script:ChecksumLines = @(Get-Content -LiteralPath $sumsPath | Where-Object { $_.Trim().Length -gt 0 })
    Check ($script:ChecksumLines.Count -eq 2) "SHA256SUMS.txt has one line per artifact ($($script:ChecksumLines.Count))"
}

foreach ($name in @($installer, $portable)) {
    $path = Join-Path $ArtifactsDir $name
    if (-not (Test-Path -LiteralPath $path)) { continue }
    $expected = Get-EntryHash $name
    Check ($null -ne $expected) "SHA256SUMS.txt lists $name"
    if ($null -ne $expected) {
        $actual = Get-Sha256Hex -Path $path
        Check ($actual -eq $expected) "SHA256SUMS.txt matches $name ($actual)"
    }
}

if (Test-Path -LiteralPath $portablePath) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $temp = Join-Path ([IO.Path]::GetTempPath()) ('verify-package-' + [Guid]::NewGuid().ToString('N'))
    New-Item -Path $temp -ItemType Directory -Force | Out-Null
    try {
        $zip = [IO.Compression.ZipFile]::OpenRead($portablePath)
        try {
            $entries = @($zip.Entries | ForEach-Object { $_.FullName })
            Check ($entries -contains 'HostLauncher.exe') 'portable ZIP contains HostLauncher.exe'
            Check ($entries -contains 'rustcluely.exe') 'portable ZIP contains rustcluely.exe'
            $launcherEntry = $zip.GetEntry('HostLauncher.exe')
            if ($null -ne $launcherEntry) {
                $launcherPath = Join-Path $temp 'HostLauncher.exe'
                [IO.Compression.ZipFileExtensions]::ExtractToFile($launcherEntry, $launcherPath, $true)
                $info = (Get-Item -LiteralPath $launcherPath).VersionInfo
                Check ($info.ProductName -eq 'UtilityApp' -and $info.FileDescription -eq 'UtilityApp') "portable HostLauncher ProductName and FileDescription are neutral ($($info.ProductName) / $($info.FileDescription))"
                Check ($info.CompanyName -eq 'Vendor') "portable HostLauncher CompanyName is neutral ($($info.CompanyName))"
                Check ($info.ProductVersion -eq $version) "portable HostLauncher ProductVersion matches package version ($($info.ProductVersion))"
                Check ($info.FileVersion -eq $version) "portable HostLauncher FileVersion matches package version ($($info.FileVersion))"
                Check ([string]$info.LegalCopyright -notmatch $productPattern) 'portable HostLauncher LegalCopyright contains no product name'
                $bytes = [IO.File]::ReadAllBytes($launcherPath)
                $unsignedBytes = Get-PayloadWithoutCertificateTable -Bytes $bytes
                $latin = [System.Text.Encoding]::GetEncoding(28591).GetString($unsignedBytes)
                $asciiBrand = [regex]::Matches($latin, $productPattern).Count
                $utf16Brand = [regex]::Matches($latin, $utf16Pattern).Count
                Check ($asciiBrand -eq 0 -and $utf16Brand -eq 0) "portable HostLauncher payload has no product string ($asciiBrand ASCII, $utf16Brand UTF-16; certificate table excluded)"
                if ($signingConfigured) {
                    Check (Test-WindowsAuthenticodeSignature -Path $launcherPath) 'portable HostLauncher signature is valid'
                }
            }
            $appEntry = $zip.GetEntry('rustcluely.exe')
            if ($null -ne $appEntry) {
                $appPath = Join-Path $temp 'rustcluely.exe'
                [IO.Compression.ZipFileExtensions]::ExtractToFile($appEntry, $appPath, $true)
                if ($signingConfigured) {
                    Check (Test-WindowsAuthenticodeSignature -Path $appPath) 'portable rustcluely.exe signature is valid'
                }
            }
        } finally {
            $zip.Dispose()
        }
    } finally {
        Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if (Test-Path -LiteralPath $installerPath) {
    if ($signingConfigured) {
        Check (Test-WindowsAuthenticodeSignature -Path $installerPath) 'installer signature is valid'
    } else {
        Write-Host 'INFO  Authenticode signing is not configured; signatures are not required.'
    }
}

Write-Host "Checks passed: $script:Passed"
Write-Host "Checks failed: $($script:Failures.Count)"
if ($script:Failures.Count -gt 0) {
    exit 1
}
exit 0
