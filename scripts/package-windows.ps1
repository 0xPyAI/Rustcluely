# Assemble a Windows x64 release from a completed desktop:build.
# Optional Authenticode signing: set RUSTCLUELY_SIGN_PFX (path to a PFX file) or
# RUSTCLUELY_SIGN_PFX_BASE64 (base64-encoded PFX) with RUSTCLUELY_SIGN_PFX_PASSWORD,
# or set RUSTCLUELY_SIGN_THUMBPRINT to use a certificate from the Windows store.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$package = Get-Content -Raw -LiteralPath "$root\package.json" | ConvertFrom-Json
$version = $package.version
$release = "$root\src-tauri\target\release"
$speech = "$root\src-tauri\sherpa-onnx"
$destination = "$root\release-artifacts"
$stem = "Rustcluely_${version}_x64"
$installer = "$stem-setup.exe"
$portable = "$stem-portable.zip"

function Find-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    if (Test-Path -LiteralPath $kits) {
        $found = Get-ChildItem -LiteralPath $kits -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    return $null
}

$tempPfx = $null
try {
    $signPfx = $env:RUSTCLUELY_SIGN_PFX
    if ($env:RUSTCLUELY_SIGN_PFX_BASE64) {
        $tempPfx = Join-Path ([IO.Path]::GetTempPath()) ("rustcluely-sign-" + [Guid]::NewGuid().ToString('N') + ".pfx")
        [IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($env:RUSTCLUELY_SIGN_PFX_BASE64))
        $signPfx = $tempPfx
    }
    $signThumbprint = $env:RUSTCLUELY_SIGN_THUMBPRINT
    $signingRequested = [bool]($signPfx -or $signThumbprint)
    $signTool = $null
    $timestampUrl = 'http://timestamp.digicert.com'
    if ($env:RUSTCLUELY_TIMESTAMP_URL) { $timestampUrl = $env:RUSTCLUELY_TIMESTAMP_URL }
    if ($signingRequested) {
        $signTool = Find-SignTool
        if (-not $signTool) { throw 'Authenticode signing was requested, but signtool.exe was not found.' }
    }

    function Invoke-AuthenticodeSign([string]$Path) {
        $signArgs = @('sign', '/fd', 'SHA256', '/tr', $timestampUrl, '/td', 'SHA256', '/d', 'Rustcluely')
        if ($signPfx) {
            $signArgs += @('/f', $signPfx)
            if ($env:RUSTCLUELY_SIGN_PFX_PASSWORD) { $signArgs += @('/p', $env:RUSTCLUELY_SIGN_PFX_PASSWORD) }
        } else {
            $signArgs += @('/sha1', $signThumbprint)
        }
        $signArgs += $Path
        & $signTool @signArgs
        if ($LASTEXITCODE -ne 0) { throw "signtool.exe failed for $Path (exit $LASTEXITCODE)." }
        $signature = Get-AuthenticodeSignature -LiteralPath $Path
        if ($signature.Status -ne 'Valid') {
            throw "Signature check failed for $Path`: $($signature.Status) $($signature.StatusMessage)"
        }
    }

    $app = Get-Item -LiteralPath "$release\rustcluely.exe"
    if ($app.VersionInfo.ProductVersion -ne $version -or $app.VersionInfo.ProductName -ne 'Rustcluely') {
        throw 'The desktop executable does not match package.json. Run npm run desktop:build first.'
    }
    if ($signingRequested) { Invoke-AuthenticodeSign $app.FullName }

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
    New-Item -Path $unpacked -ItemType Directory -Force | Out-Null
    Copy-Item -LiteralPath $files -Destination $unpacked -Force
    # Build a neutral launcher with scrubbed metadata for later launches.
    $neutralLauncher = "$unpacked\HostLauncher.exe"
    $maker = Start-Process -FilePath $app.FullName -ArgumentList @('--make-launcher', $neutralLauncher) -Wait -PassThru
    if ($maker.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $neutralLauncher)) {
        throw 'Could not create the neutral HostLauncher.exe for the portable package.'
    }
    $files += $neutralLauncher
    $installerPath = "$destination\$installer"
    Copy-Item -LiteralPath "$release\bundle\nsis\$installer" -Destination $installerPath -Force
    if ($signingRequested) { Invoke-AuthenticodeSign $installerPath }
    # Only include the verified file list in the archive, even if users keep extra files in portable.
    Compress-Archive -LiteralPath $files -DestinationPath "$destination\$portable" -Force

    $checksums = foreach ($name in @($installer, $portable)) {
        $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath "$destination\$name").Hash.ToLowerInvariant()
        "$digest  $name"
    }
    $checksums | Set-Content -LiteralPath "$destination\SHA256SUMS.txt" -Encoding ASCII
    $checksums
} finally {
    if ($tempPfx -and (Test-Path -LiteralPath $tempPfx)) {
        Remove-Item -LiteralPath $tempPfx -Force
    }
}
