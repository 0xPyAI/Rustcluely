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
$maker = Start-Process -FilePath $app -ArgumentList @('--make-launcher', ('"' + $launcher + '"')) -Wait -PassThru
if ($maker.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $launcher)) {
    throw 'Could not create the neutral HostLauncher.exe before bundling.'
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
