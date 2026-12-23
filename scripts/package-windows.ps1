# Assemble a Windows x64 release from a completed desktop:build.
# Optional Authenticode signing uses the shared scripts/windows-signing.ps1
# environment variables. Set them for both desktop:build and desktop:package
# so the installer embeds a signed HostLauncher.exe.
$ErrorActionPreference = 'Stop'
$systemModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'
if ((Test-Path -LiteralPath $systemModulePath) -and (($env:PSModulePath -split ';') -notcontains $systemModulePath)) {
    $env:PSModulePath = "$systemModulePath;$env:PSModulePath"
}
$root = Split-Path -Parent $PSScriptRoot
$package = Get-Content -Raw -LiteralPath "$root\package.json" | ConvertFrom-Json
$version = $package.version
$release = "$root\src-tauri\target\release"
$speech = "$root\src-tauri\sherpa-onnx"
$destination = "$root\release-artifacts"
$stem = "Rustcluely_${version}_x64"
$installer = "$stem-setup.exe"
$portable = "$stem-portable.zip"

function Get-Sha256Hex {
    param([Parameter(Mandatory = $true)][string]$Path)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        try { $bytes = $sha.ComputeHash($stream) } finally { $stream.Dispose() }
    } finally { $sha.Dispose() }
    return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

. (Join-Path $PSScriptRoot 'windows-signing.ps1')
$signing = $null
try {
    $signing = New-WindowsSigningContext -Description 'Rustcluely'

    $app = Get-Item -LiteralPath "$release\rustcluely.exe"
    if ($app.VersionInfo.ProductVersion -ne $version -or $app.VersionInfo.ProductName -ne 'Rustcluely') {
        throw 'The desktop executable does not match package.json. Run npm run desktop:build first.'
    }
    if ($signing.Requested -and -not (Test-WindowsAuthenticodeSignature -Path $app.FullName)) {
        Invoke-WindowsAuthenticodeSign -Context $signing -Path $app.FullName
    }

    $files = @(
        $app.FullName
        "$root\LICENSE"
        "$root\src-tauri\samples\LibriSpeech-NOTICE.txt"
        "$speech\sherpa-onnx-c-api.dll"
        "$speech\onnxruntime.dll"
        "$speech\sherpa-onnx-LICENSE.txt"
        "$speech\onnxruntime-LICENSE.txt"
        "$speech\onnxruntime-ThirdPartyNotices.txt"
    )

    # GNU builds import the WebView2 loader. MSVC can link it statically.
    if (Test-Path -LiteralPath "$release\WebView2Loader.dll") {
        $files += "$release\WebView2Loader.dll"
    }
    $unpacked = "$destination\portable"
    if (Test-Path -LiteralPath $unpacked) {
        Remove-Item -LiteralPath $unpacked -Recurse -Force
    }
    New-Item -Path $unpacked -ItemType Directory -Force | Out-Null
    Copy-Item -LiteralPath $files -Destination $unpacked -Force

    # The launcher was generated and optionally signed by the beforeBundleCommand
    # hook so the installer and portable ZIP contain the same signed binary.
    $prebuiltLauncher = "$release\HostLauncher.exe"
    $neutralLauncher = "$unpacked\HostLauncher.exe"
    if (-not (Test-Path -LiteralPath $prebuiltLauncher)) {
        throw 'HostLauncher.exe is missing from the release folder. Run npm run desktop:build first.'
    }
    $launcherInfo = (Get-Item -LiteralPath $prebuiltLauncher).VersionInfo
    if ($launcherInfo.ProductVersion -ne $version -or $launcherInfo.ProductName -ne 'UtilityApp') {
        throw "HostLauncher.exe metadata mismatch (ProductName=$($launcherInfo.ProductName), ProductVersion=$($launcherInfo.ProductVersion), expected UtilityApp/$version). Run npm run desktop:build first."
    }
    if ($signing.Requested -and -not (Test-WindowsAuthenticodeSignature -Path $prebuiltLauncher)) {
        throw 'HostLauncher.exe is not signed. Set the signing variables for npm run desktop:build so the installer embeds a signed launcher.'
    }
    Copy-Item -LiteralPath $prebuiltLauncher -Destination $neutralLauncher -Force
    $files += $neutralLauncher

    $installerPath = "$destination\$installer"
    Copy-Item -LiteralPath "$release\bundle\nsis\$installer" -Destination $installerPath -Force
    if ($signing.Requested) { Invoke-WindowsAuthenticodeSign -Context $signing -Path $installerPath }
    # Only include the verified file list in the archive, even if users keep extra files in portable.
    Compress-Archive -LiteralPath $files -DestinationPath "$destination\$portable" -Force

    $checksums = foreach ($name in @($installer, $portable)) {
        $digest = Get-Sha256Hex -Path "$destination\$name"
        "$digest  $name"
    }
    $checksums | Set-Content -LiteralPath "$destination\SHA256SUMS.txt" -Encoding ASCII
    $checksums
} finally {
    Close-WindowsSigningContext -Context $signing
}
