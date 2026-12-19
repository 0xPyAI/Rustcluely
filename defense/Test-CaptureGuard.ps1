#requires -Version 5.1
<#
.SYNOPSIS
Self-test for CaptureGuard. Creates two temporary windows, one that hides from
screen capture and one that does not, then checks the detector output.
#>
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'CaptureGuard.ps1')

if (-not ('CaptureGuardTest.Windows' -as [type])) {
    Add-Type -Language CSharp -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace CaptureGuardTest
{
    public static class Windows
    {
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern IntPtr CreateWindowExW(uint exStyle, string className, string windowName, uint style, int x, int y, int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);

        [DllImport("user32.dll")]
        public static extern bool ShowWindow(IntPtr hWnd, int command);

        [DllImport("user32.dll")]
        public static extern bool DestroyWindow(IntPtr hWnd);

        [DllImport("user32.dll", SetLastError = true)]
        public static extern bool SetWindowDisplayAffinity(IntPtr hWnd, uint affinity);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
        public static extern IntPtr GetModuleHandleW(string name);

        public static IntPtr Create(string title, uint exStyle, uint affinity)
        {
            uint style = 0x80000000u | 0x10000000u;
            IntPtr hWnd = CreateWindowExW(exStyle, "STATIC", title, style, -3000, -3000, 240, 80, IntPtr.Zero, IntPtr.Zero, GetModuleHandleW(null), IntPtr.Zero);
            if (hWnd == IntPtr.Zero) throw new Exception("CreateWindowExW failed: " + Marshal.GetLastWin32Error());
            ShowWindow(hWnd, 8);
            if (affinity != 0 && !SetWindowDisplayAffinity(hWnd, affinity)) throw new Exception("SetWindowDisplayAffinity failed: " + Marshal.GetLastWin32Error());
            return hWnd;
        }
    }
}
'@
}

$failures = New-Object System.Collections.Generic.List[string]

function Assert-CaptureGuard {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        Write-Host ('PASS ' + $Message)
    } else {
        Write-Host ('FAIL ' + $Message)
        $failures.Add($Message)
    }
}

$hiddenTitle = 'CaptureGuardSelfTest-Hidden'
$normalTitle = 'CaptureGuardSelfTest-Normal'
$hidden = [IntPtr]::Zero
$normal = [IntPtr]::Zero
$tempFile = $null
$tempJson = $null

try {
    $hidden = [CaptureGuardTest.Windows]::Create($hiddenTitle, 0, 0x11)
    $normal = [CaptureGuardTest.Windows]::Create($normalTitle, 0, 0)

    $knownBad = Get-CaptureGuardKnownBad -Path (Join-Path $PSScriptRoot 'known-bad.json')
    $report = @(Get-CaptureGuardWindowReport -KnownBad $knownBad)

    $hiddenRow = $report | Where-Object { $_.Title -eq $hiddenTitle } | Select-Object -First 1
    $normalRow = $report | Where-Object { $_.Title -eq $normalTitle } | Select-Object -First 1

    Assert-CaptureGuard ($null -ne $hiddenRow) 'hidden window appears in the scan'
    if ($null -ne $hiddenRow) {
        Assert-CaptureGuard ($hiddenRow.HiddenFromCapture) 'hidden window reports WDA_EXCLUDEFROMCAPTURE'
        Assert-CaptureGuard ($hiddenRow.DisplayAffinity -eq 17) 'display affinity value is 0x11'
        Assert-CaptureGuard ($hiddenRow.Score -ge 60) 'hidden window reaches the score threshold'
    }

    Assert-CaptureGuard ($null -ne $normalRow) 'normal window appears in the scan'
    if ($null -ne $normalRow) {
        Assert-CaptureGuard (-not $normalRow.HiddenFromCapture) 'normal window is not marked as hidden'
        Assert-CaptureGuard ($normalRow.Score -lt 40) 'normal window stays below the score threshold'
    }

    $tempFile = [System.IO.Path]::GetTempFileName()
    Set-Content -LiteralPath $tempFile -Value 'captureguard-test'
    $hash = (Get-FileHash -LiteralPath $tempFile -Algorithm SHA256).Hash

    $tempJson = [System.IO.Path]::GetTempFileName()
    @{ names = @('rustcluely.exe'); sha256 = @($hash) } | ConvertTo-Json | Set-Content -LiteralPath $tempJson
    $blockList = Get-CaptureGuardKnownBad -Path $tempJson

    Assert-CaptureGuard ($blockList.Sha256.Contains($hash)) 'hash block list loads'
    Assert-CaptureGuard ($blockList.Names.Contains('RUSTCLUELY.EXE')) 'name block list ignores case'
} finally {
    if ($hidden -ne [IntPtr]::Zero) { [void][CaptureGuardTest.Windows]::DestroyWindow($hidden) }
    if ($normal -ne [IntPtr]::Zero) { [void][CaptureGuardTest.Windows]::DestroyWindow($normal) }
    if ($tempFile -and (Test-Path -LiteralPath $tempFile)) { Remove-Item -LiteralPath $tempFile -Force }
    if ($tempJson -and (Test-Path -LiteralPath $tempJson)) { Remove-Item -LiteralPath $tempJson -Force }
}

if ($failures.Count -gt 0) {
    Write-Host ('{0} check(s) failed.' -f $failures.Count)
    exit 1
}

Write-Host 'All CaptureGuard checks passed.'
exit 0
