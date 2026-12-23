# Tauri beforeBundleCommand hook: generate the scrubbed neutral launcher from
# the freshly built release executable and sign it before NSIS bundles it.
$ErrorActionPreference = 'Stop'
$systemModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'
if ((Test-Path -LiteralPath $systemModulePath) -and (($env:PSModulePath -split ';') -notcontains $systemModulePath)) {
    $env:PSModulePath = "$systemModulePath;$env:PSModulePath"
}
$root = Split-Path -Parent $PSScriptRoot
$release = Join-Path $root 'src-tauri\target\release'
$app = Join-Path $release 'rustcluely.exe'
$launcher = Join-Path $release 'HostLauncher.exe'
if (-not (Test-Path -LiteralPath $app)) {
    throw "Release executable not found: $app. Run the desktop build first."
}
$pkgVersion = [string]((Get-Content -Raw -LiteralPath (Join-Path $root 'package.json') | ConvertFrom-Json).version)
if (Test-Path -LiteralPath $launcher) {
    Remove-Item -LiteralPath $launcher -Force
}
$maker = Start-Process -FilePath $app -ArgumentList @('--make-launcher', ('"' + $launcher + '"')) -Wait -PassThru
if ($maker.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $launcher)) {
    throw "Could not create the neutral HostLauncher.exe before bundling (exit $($maker.ExitCode))."
}
$launcherVersion = (Get-Item -LiteralPath $launcher).VersionInfo.ProductVersion
if ($launcherVersion -ne $pkgVersion) {
    throw "HostLauncher.exe ProductVersion is '$launcherVersion', expected '$pkgVersion'. Run npm run desktop:build first."
}
. (Join-Path $PSScriptRoot 'windows-signing.ps1')
$signing = New-WindowsSigningContext -Description 'UtilityApp'
try {
    if ($signing.Requested) {
        Invoke-WindowsAuthenticodeSign -Context $signing -Path $launcher
        Invoke-WindowsAuthenticodeSign -Context $signing -Path $app
    }
} finally {
    Close-WindowsSigningContext -Context $signing
}
