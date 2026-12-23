#requires -Version 5.1
<#
.SYNOPSIS
Verify that patched crates resolve to local src-tauri/vendor path dependencies.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$manifestPath = Join-Path $repoRoot 'src-tauri\Cargo.toml'
$vendorRoot = (Resolve-Path -LiteralPath (Join-Path $repoRoot 'src-tauri\vendor')).Path.TrimEnd('\') + '\'

# Do not merge stderr into $raw: cargo warnings on stderr would corrupt JSON parsing.
$raw = & cargo metadata --manifest-path $manifestPath --format-version 1 --locked
if ($LASTEXITCODE -ne 0) {
    Write-Host "FAIL  cargo metadata exited with code $LASTEXITCODE"
    exit 1
}
$meta = ($raw -join "`n") | ConvertFrom-Json

$names = @('tao', 'wry', 'tauri-runtime-wry', 'global-hotkey')
$failed = $false
foreach ($name in $names) {
    $matches = @($meta.packages | Where-Object { $_.name -eq $name })
    if ($matches.Count -ne 1) {
        Write-Host "FAIL  expected exactly one '$name' package in cargo metadata, found $($matches.Count)"
        $failed = $true
        continue
    }
    $pkg = $matches[0]
    if ($null -ne $pkg.source) {
        Write-Host "FAIL  $name $($pkg.version) has non-path source: $($pkg.source)"
        $failed = $true
        continue
    }
    $manifestDir = Split-Path -Parent ([string]$pkg.manifest_path)
    $normalizedDir = $manifestDir.TrimEnd('\') + '\'
    if (-not $normalizedDir.StartsWith($vendorRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
        Write-Host "FAIL  $name resolves outside src-tauri/vendor: $manifestDir"
        $failed = $true
        continue
    }
    Write-Host "PASS  $name $($pkg.version) resolves to local vendor path ($manifestDir)"
}

if ($failed) { exit 1 }
exit 0
