# Assemble a Windows x64 release from a completed desktop:build.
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
$app = Get-Item -LiteralPath "$release\rustcluely.exe"
if ($app.VersionInfo.ProductVersion -ne $version -or $app.VersionInfo.ProductName -ne 'Rustcluely') {
    throw 'The desktop executable does not match package.json. Run npm run desktop:build first.'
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
New-Item -Path $unpacked -ItemType Directory -Force | Out-Null
Copy-Item -LiteralPath $files -Destination $unpacked -Force
Copy-Item -LiteralPath "$release\bundle\nsis\$installer" -Destination $destination -Force
# Only include the verified file list in the archive, even if users keep extra files in portable.
Compress-Archive -LiteralPath $files -DestinationPath "$destination\$portable" -Force

$checksums = foreach ($name in @($installer, $portable)) {
    $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath "$destination\$name").Hash.ToLowerInvariant()
    "$digest  $name"
}
$checksums | Set-Content -LiteralPath "$destination\SHA256SUMS.txt" -Encoding ASCII
$checksums
