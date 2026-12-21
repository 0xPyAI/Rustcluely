# Shared optional Authenticode signing helpers for Windows release scripts.
# Request signing with RUSTCLUELY_SIGN_PFX (or RUSTCLUELY_SIGN_PFX_BASE64 and
# RUSTCLUELY_SIGN_PFX_PASSWORD) or RUSTCLUELY_SIGN_THUMBPRINT.

$systemModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'
if ((Test-Path -LiteralPath $systemModulePath) -and (($env:PSModulePath -split ';') -notcontains $systemModulePath)) {
    $env:PSModulePath = "$systemModulePath;$env:PSModulePath"
}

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

function New-WindowsSigningContext {
    param([string]$Description = 'Rustcluely')
    $tempPfx = $null
    $signPfx = $env:RUSTCLUELY_SIGN_PFX
    if ($env:RUSTCLUELY_SIGN_PFX_BASE64) {
        $tempPfx = Join-Path ([IO.Path]::GetTempPath()) ("rustcluely-sign-" + [Guid]::NewGuid().ToString('N') + ".pfx")
        [IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($env:RUSTCLUELY_SIGN_PFX_BASE64))
        $signPfx = $tempPfx
    }
    $signThumbprint = $env:RUSTCLUELY_SIGN_THUMBPRINT
    $requested = [bool]($signPfx -or $signThumbprint)
    $timestampUrl = 'http://timestamp.digicert.com'
    if ($env:RUSTCLUELY_TIMESTAMP_URL) { $timestampUrl = $env:RUSTCLUELY_TIMESTAMP_URL }
    $signTool = $null
    if ($requested) {
        $signTool = Find-SignTool
        if (-not $signTool) {
            if ($tempPfx -and (Test-Path -LiteralPath $tempPfx)) {
                Remove-Item -LiteralPath $tempPfx -Force -ErrorAction SilentlyContinue
            }
            throw 'Authenticode signing was requested, but signtool.exe was not found.'
        }
    }
    [pscustomobject]@{
        Requested = $requested
        Pfx = $signPfx
        TempPfx = $tempPfx
        Thumbprint = $signThumbprint
        TimestampUrl = $timestampUrl
        SignTool = $signTool
        Description = $Description
    }
}

function Invoke-SignToolCommand {
    param(
        [Parameter(Mandatory = $true)][string]$Tool,
        [Parameter(Mandatory = $true)][string[]]$Arguments
    )
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & $Tool @Arguments 2>&1 | Out-String
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    [pscustomobject]@{ ExitCode = $code; Output = $output.Trim() }
}

function Invoke-WindowsAuthenticodeSign {
    param(
        [Parameter(Mandatory = $true)]$Context,
        [Parameter(Mandatory = $true)][string]$Path
    )
    if (-not $Context.Requested) { return }
    $signArgs = @('sign', '/fd', 'SHA256', '/tr', $Context.TimestampUrl, '/td', 'SHA256', '/d', $Context.Description)
    if ($Context.Pfx) {
        $signArgs += @('/f', $Context.Pfx)
        if ($env:RUSTCLUELY_SIGN_PFX_PASSWORD) { $signArgs += @('/p', $env:RUSTCLUELY_SIGN_PFX_PASSWORD) }
    } else {
        $signArgs += @('/sha1', $Context.Thumbprint)
    }
    $signArgs += $Path
    $result = Invoke-SignToolCommand -Tool $Context.SignTool -Arguments $signArgs
    if ($result.ExitCode -ne 0) {
        throw "signtool.exe failed for $Path (exit $($result.ExitCode)): $($result.Output)"
    }
    if (-not (Test-WindowsAuthenticodeSignature -Path $Path -Context $Context)) {
        throw "Signature check failed for $Path."
    }
}

function Test-WindowsAuthenticodeSignature {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        $Context
    )
    if (-not (Test-Path -LiteralPath $Path)) { return $false }
    $signTool = if ($Context -and $Context.SignTool) { $Context.SignTool } else { Find-SignTool }
    if (-not $signTool) { return $false }
    # Verify with signtool itself so verification does not depend on PowerShell
    # security module autoloading when launched from a PowerShell 7 parent.
    $result = Invoke-SignToolCommand -Tool $signTool -Arguments @('verify', '/pa', '/q', $Path)
    if ($result.ExitCode -eq 0) { return $true }
    Write-Verbose $result.Output
    return $false
}

function Close-WindowsSigningContext {
    param($Context)
    if ($Context -and $Context.TempPfx -and (Test-Path -LiteralPath $Context.TempPfx)) {
        Remove-Item -LiteralPath $Context.TempPfx -Force -ErrorAction SilentlyContinue
    }
}
