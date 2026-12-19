#requires -Version 5.1
<#
.SYNOPSIS
Find or stop windows that hide from screen capture.

.DESCRIPTION
Scan mode prints every visible top-level window whose suspicion score reaches
-MinimumScore. Watch mode repeats the scan. -Kill stops a matching process when
the window hides from capture or the binary matches known-bad.json.

.EXAMPLE
.\Invoke-CaptureGuard.ps1

.EXAMPLE
.\Invoke-CaptureGuard.ps1 -Mode Watch -Kill -Yes

.EXAMPLE
.\Invoke-CaptureGuard.ps1 -AsJson | Out-File .\report.json
#>
[CmdletBinding()]
param(
    [ValidateSet('Scan', 'Watch')]
    [string]$Mode = 'Scan',

    [int]$IntervalSeconds = 2,

    [int]$DurationSeconds = 0,

    [int]$MinimumScore = 40,

    [switch]$Kill,

    [switch]$Yes,

    [switch]$AsJson,

    [switch]$IncludeClean,

    [string]$KnownBadPath = '',

    [string]$LogPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'CaptureGuard.ps1')

if (-not $KnownBadPath) { $KnownBadPath = Join-Path $script:CaptureGuardRoot 'known-bad.json' }

function Write-CaptureGuardLog {
    param([string]$Message)
    $line = '{0} {1}' -f (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'), $Message
    Write-Host $line
    if ($LogPath) { Add-Content -LiteralPath $LogPath -Value $line }
}

function Select-CaptureGuardReport {
    param([object[]]$Report)
    $selected = @($Report | Where-Object { $_.Score -ge $MinimumScore })
    if ($IncludeClean) { return @($Report) }
    return $selected
}

function Invoke-CaptureGuardCycle {
    param([switch]$Quiet)

    $knownBad = Get-CaptureGuardKnownBad -Path $KnownBadPath
    $report = Get-CaptureGuardWindowReport -KnownBad $knownBad
    $selected = @(Select-CaptureGuardReport -Report $report)

    if (-not $Quiet) {
        if ($selected.Count -eq 0) {
            Write-Host 'No window reached the score threshold.'
        } else {
            $selected |
                Sort-Object -Property Score -Descending |
                Format-Table -AutoSize -Wrap Score, ProcessId, ProcessName, HiddenFromCapture, DisplayAffinity, Title, Reasons |
                Out-Host
        }
    }

    if ($Kill) {
        $victims = @($selected | Where-Object {
            $_.ProcessId -ne $PID -and
            ($_.HiddenFromCapture -or $_.KnownHash -or $_.KnownName) -and
            $_.Score -ge $MinimumScore
        } | Sort-Object -Property ProcessId -Unique)

        foreach ($victim in $victims) {
            $label = '{0} (pid {1})' -f $victim.ProcessName, $victim.ProcessId
            if (-not $Yes) {
                $answer = Read-Host ('Stop ' + $label + '? [y/N]')
                if ($answer -notmatch '^(y|yes)$') { continue }
            }
            try {
                Stop-Process -Id $victim.ProcessId -Force -ErrorAction Stop
                Write-CaptureGuardLog ('stopped ' + $label)
            } catch {
                Write-CaptureGuardLog ('could not stop ' + $label + ': ' + $_.Exception.Message)
            }
        }
    }

    return $selected
}

if ($Mode -eq 'Scan') {
    if ($AsJson) {
        $result = @(Invoke-CaptureGuardCycle -Quiet)
        $result | ConvertTo-Json -Depth 6
    } else {
        [void](Invoke-CaptureGuardCycle)
    }
    exit 0
}

Write-CaptureGuardLog ('watch started; threshold {0}; kill {1}' -f $MinimumScore, [bool]$Kill)
$started = Get-Date
$seen = @{}
while ($true) {
    $selected = @(Invoke-CaptureGuardCycle -Quiet)
    $current = @{}
    foreach ($item in $selected) {
        $key = '{0}:{1}' -f $item.ProcessId, $item.Title
        $current[$key] = $true
        if (-not $seen.ContainsKey($key)) {
            Write-CaptureGuardLog ('match score {0}: {1} (pid {2}) {3}' -f $item.Score, $item.ProcessName, $item.ProcessId, $item.Reasons)
        }
    }
    $seen = $current
    Start-Sleep -Seconds $IntervalSeconds
    if ($DurationSeconds -gt 0 -and ((Get-Date) - $started).TotalSeconds -ge $DurationSeconds) { break }
}
Write-CaptureGuardLog 'watch stopped'
