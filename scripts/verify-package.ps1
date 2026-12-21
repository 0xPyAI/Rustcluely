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
                Check ([string]$info.LegalCopyright -notmatch $productPattern) 'portable HostLauncher LegalCopyright contains no product name'
                $bytes = [IO.File]::ReadAllBytes($launcherPath)
                $latin = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)
                $asciiBrand = [regex]::Matches($latin, $productPattern).Count
                $utf16Brand = [regex]::Matches($latin, $utf16Pattern).Count
                Check ($asciiBrand -eq 0 -and $utf16Brand -eq 0) "portable HostLauncher has no product string ($asciiBrand ASCII, $utf16Brand UTF-16)"
                if ($signingConfigured) {
                    $launcherSignature = Get-AuthenticodeSignature -LiteralPath $launcherPath
                    Check ($launcherSignature.Status -eq 'Valid') "portable HostLauncher signature is valid ($($launcherSignature.Status))"
                }
            }
            $appEntry = $zip.GetEntry('rustcluely.exe')
            if ($null -ne $appEntry) {
                $appPath = Join-Path $temp 'rustcluely.exe'
                [IO.Compression.ZipFileExtensions]::ExtractToFile($appEntry, $appPath, $true)
                if ($signingConfigured) {
                    $appSignature = Get-AuthenticodeSignature -LiteralPath $appPath
                    Check ($appSignature.Status -eq 'Valid') "portable rustcluely.exe signature is valid ($($appSignature.Status))"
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
        $installerSignature = Get-AuthenticodeSignature -LiteralPath $installerPath
        Check ($installerSignature.Status -eq 'Valid') "installer signature is valid ($($installerSignature.Status))"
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
