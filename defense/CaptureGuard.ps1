#requires -Version 5.1
Set-StrictMode -Version Latest

# CaptureGuard: find top-level windows that hide from screen capture and score
# them as overlay candidates. The module is read-only. Invoke-CaptureGuard.ps1
# adds filtering, watch mode and optional process termination.

if (-not ('CaptureGuard.Native' -as [type])) {
    Add-Type -Language CSharp -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace CaptureGuard
{
    public static class Native
    {
        public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll")]
        public static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);

        [DllImport("user32.dll")]
        public static extern bool IsWindowVisible(IntPtr hWnd);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder text, int count);

        [DllImport("user32.dll")]
        public static extern int GetWindowTextLengthW(IntPtr hWnd);

        [DllImport("user32.dll")]
        public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);

        [DllImport("user32.dll", SetLastError = true)]
        public static extern bool GetWindowDisplayAffinity(IntPtr hWnd, out uint affinity);

        [DllImport("user32.dll")]
        public static extern int GetWindowLongW(IntPtr hWnd, int index);

        public const int GWL_EXSTYLE = -20;

        public static IntPtr[] TopLevelWindows()
        {
            List<IntPtr> handles = new List<IntPtr>();
            EnumWindows(delegate(IntPtr hWnd, IntPtr lParam)
            {
                handles.Add(hWnd);
                return true;
            }, IntPtr.Zero);
            return handles.ToArray();
        }
    }
}
'@
}

$script:CaptureGuardRoot = $PSScriptRoot

$script:WdaNone = [uint32]0
$script:WdaMonitor = [uint32]1
$script:WdaExcludeFromCapture = [uint32]0x11

$script:WsExTopmost = [uint32]0x00000008
$script:WsExTransparent = [uint32]0x00000020
$script:WsExToolWindow = [uint32]0x00000080
$script:WsExLayered = [uint32]0x00080000
$script:WsExNoActivate = [uint32]0x08000000

function Get-CaptureGuardKnownBad {
    <#
    .SYNOPSIS
    Read the name and SHA-256 block list.
    #>
    [CmdletBinding()]
    param(
        [string]$Path
    )

    if (-not $Path) { $Path = Join-Path $script:CaptureGuardRoot 'known-bad.json' }

    $names = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
    $hashes = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)

    if (Test-Path -LiteralPath $Path) {
        $json = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
        if ($json.PSObject.Properties.Name -contains 'names') {
            foreach ($name in $json.names) { [void]$names.Add([string]$name) }
        }
        if ($json.PSObject.Properties.Name -contains 'sha256') {
            foreach ($hash in $json.sha256) { [void]$hashes.Add([string]$hash) }
        }
    }

    [pscustomobject]@{
        Path   = $Path
        Names  = $names
        Sha256 = $hashes
    }
}

function Get-CaptureGuardWindowReport {
    <#
    .SYNOPSIS
    Return one record per visible top-level window with a suspicion score.
    #>
    [CmdletBinding()]
    param(
        [object]$KnownBad
    )

    if ($null -eq $KnownBad) {
        $KnownBad = Get-CaptureGuardKnownBad
    }

    $pathCache = @{}
    $hashCache = @{}
    $results = New-Object System.Collections.Generic.List[object]

    foreach ($hWnd in [CaptureGuard.Native]::TopLevelWindows()) {
        if (-not [CaptureGuard.Native]::IsWindowVisible($hWnd)) { continue }

        $length = [CaptureGuard.Native]::GetWindowTextLengthW($hWnd)
        $title = ''
        if ($length -gt 0) {
            $builder = New-Object System.Text.StringBuilder ($length + 1)
            [void][CaptureGuard.Native]::GetWindowTextW($hWnd, $builder, $builder.Capacity)
            $title = $builder.ToString()
        }

        $processId = [uint32]0
        [void][CaptureGuard.Native]::GetWindowThreadProcessId($hWnd, [ref]$processId)

        $affinity = [uint32]0
        $affinityOk = [CaptureGuard.Native]::GetWindowDisplayAffinity($hWnd, [ref]$affinity)
        if (-not $affinityOk) { $affinity = [uint32]0 }

        $rawStyle = [CaptureGuard.Native]::GetWindowLongW($hWnd, [CaptureGuard.Native]::GWL_EXSTYLE)
        $exStyle = [uint32]([int64]$rawStyle -band 0xFFFFFFFFL)

        $processName = $null
        $processPath = $null
        if ($processId -gt 0) {
            try {
                $process = Get-Process -Id $processId -ErrorAction Stop
                $processName = $process.ProcessName
                try { $processPath = $process.Path } catch { $processPath = $null }
            } catch {
                $processName = $null
            }
        }

        $hash = $null
        if ($null -ne $processPath -and $processPath.Length -gt 0) {
            $key = $processPath.ToLowerInvariant()
            if (-not $pathCache.ContainsKey($key)) {
                $pathCache[$key] = $true
                try { $hashCache[$key] = (Get-FileHash -LiteralPath $processPath -Algorithm SHA256).Hash } catch { $hashCache[$key] = $null }
            }
            $hash = $hashCache[$key]
        }

        $hidden = $affinity -eq $script:WdaExcludeFromCapture
        $monitored = $affinity -eq $script:WdaMonitor
        $toolWindow = ($exStyle -band $script:WsExToolWindow) -ne 0
        $noActivate = ($exStyle -band $script:WsExNoActivate) -ne 0
        $layered = ($exStyle -band $script:WsExLayered) -ne 0
        $topMost = ($exStyle -band $script:WsExTopmost) -ne 0
        $transparent = ($exStyle -band $script:WsExTransparent) -ne 0

        $knownName = $false
        if ($null -ne $processName -and $KnownBad.Names.Contains($processName + '.exe')) { $knownName = $true }
        $knownHash = $false
        if ($null -ne $hash -and $KnownBad.Sha256.Contains($hash)) { $knownHash = $true }

        $score = 0
        $reasons = New-Object System.Collections.Generic.List[string]

        if ($hidden) { $score += 60; $reasons.Add('display affinity WDA_EXCLUDEFROMCAPTURE') }
        elseif ($monitored) { $score += 25; $reasons.Add('display affinity WDA_MONITOR') }
        if ($layered -and $toolWindow -and $noActivate) { $score += 15; $reasons.Add('overlay window styles') }
        if ($topMost -and $layered) { $score += 5; $reasons.Add('topmost layered window') }
        if ($transparent) { $score += 5; $reasons.Add('click-through style') }
        if ($knownName) { $score += 20; $reasons.Add('known process name') }
        if ($knownHash) { $score += 40; $reasons.Add('known binary hash') }

        if ($title.Length -eq 0 -and $score -eq 0) { continue }

        $results.Add([pscustomobject]@{
            Score             = $score
            ProcessId         = $processId
            ProcessName       = $processName
            ProcessPath       = $processPath
            Sha256            = $hash
            Title             = $title
            DisplayAffinity   = $affinity
            HiddenFromCapture = $hidden
            MonitoredOnly     = $monitored
            ToolWindow        = $toolWindow
            NoActivate        = $noActivate
            Layered           = $layered
            TopMost           = $topMost
            Transparent       = $transparent
            KnownName         = $knownName
            KnownHash         = $knownHash
            Reasons           = ($reasons -join '; ')
        })
    }

    return $results.ToArray()
}
