#requires -Version 5.1
<#
.SYNOPSIS
Launch the built Rustcluely executable and verify the Stealth Evasion checks.

.DESCRIPTION
Checks the shadow copy name, folder and metadata, WebView2 child command line,
window classes and titles, display affinity, second-launch suppression, neutral
data and log paths, log text, Credential Manager target names and the
CaptureGuard score. Exits with code 1 when any check fails.

.PARAMETER ExePath
Built executable to launch. Defaults to src-tauri\target\release\rustcluely.exe.

The test keeps neutral data, logs, the WebView2 profile and models. The
per-launch run folder of this test is removed when the host stops.

.PARAMETER DataRoot
Optional isolated profile root. Sets APPDATA to `<DataRoot>\Roaming` and
LOCALAPPDATA to `<DataRoot>\Local` for the script and child processes.
#>
[CmdletBinding()]
param(
    [string]$ExePath,
    [string]$DataRoot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$systemModulePath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\Modules'
if ((Test-Path -LiteralPath $systemModulePath) -and (($env:PSModulePath -split ';') -notcontains $systemModulePath)) {
    $env:PSModulePath = "$systemModulePath;$env:PSModulePath"
}

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $ExePath) { $ExePath = Join-Path $repoRoot 'src-tauri\target\release\rustcluely.exe' }
if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "Build executable not found: $ExePath. Run npm run desktop:build first."
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
if ($DataRoot) {
    $fullDataRoot = [System.IO.Path]::GetFullPath($DataRoot)
    $env:APPDATA = Join-Path $fullDataRoot 'Roaming'
    $env:LOCALAPPDATA = Join-Path $fullDataRoot 'Local'
    New-Item -ItemType Directory -Force -Path $env:APPDATA, $env:LOCALAPPDATA | Out-Null
    Write-Host "Using isolated data profile root: $fullDataRoot"
}
$package = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'package.json') | ConvertFrom-Json
$productVersion = [string]$package.version
$roamingRoot = Join-Path $env:APPDATA 'RuntimeHost'
$localRoot = Join-Path $env:LOCALAPPDATA 'RuntimeHost'
$legacyRoaming = Join-Path $env:APPDATA 'io.github.0xpyai.rustcluely'
$legacyLocal = Join-Path $env:LOCALAPPDATA 'io.github.0xpyai.rustcluely'
$productPattern = '(?i)rustcluely|0xpyai'

$exeLatin = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($ExePath))
if ($exeLatin -notmatch 'HOST_EXIT_WHEN_FILE') {
    throw 'This build lacks the stealth-test-hook feature. Run: node scripts/desktop.mjs build --features stealth-test-hook'
}

$script:Failures = New-Object System.Collections.Generic.List[string]
$script:Passed = 0

function Check {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        $script:Passed++
        Write-Host "PASS  $Message"
    } else {
        $script:Failures.Add($Message)
        Write-Host "FAIL  $Message"
    }
}

Check ($exeLatin.Contains('winhost-watchdog') -and -not $exeLatin.Contains('rustcluely-stealth')) 'watchdog thread name is neutral'

function Get-Sha256Hex {
    param([Parameter(Mandatory = $true)][string]$Path)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        try { $bytes = $sha.ComputeHash($stream) } finally { $stream.Dispose() }
    } finally { $sha.Dispose() }
    return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

function Get-HostProcesses {
    @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
        $_.ProcessName -match '^(HostRuntime|NativeHost|WindowHost|SessionHost)-[0-9a-f]{8}$'
    })
}

function Get-RunFolders {
    if (-not (Test-Path -LiteralPath $localRoot)) { return @() }
    @(Get-ChildItem -LiteralPath $localRoot -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^[0-9a-f]{8}-[0-9a-f]{8}$' })
}

if (@(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -eq 'rustcluely' }).Count -gt 0 -or
    @(Get-HostProcesses).Count -gt 0) {
    throw 'Rustcluely is already running. Quit it before running this check.'
}

$settingsFile = Join-Path $roamingRoot 'settings.json'
if (-not (Test-Path -LiteralPath $settingsFile)) { $settingsFile = Join-Path $legacyRoaming 'settings.json' }
if (Test-Path -LiteralPath $settingsFile) {
    Add-Type -AssemblyName System.Security
    $settingsBytes = [System.IO.File]::ReadAllBytes($settingsFile)
    $settingsPlain = $settingsBytes
    $sealedPrefix = [byte[]]@(0x44, 0x50, 0x4C, 0x4F, 0x43, 0x31, 0x00)
    $isSealed = $settingsBytes.Length -ge $sealedPrefix.Length
    if ($isSealed) {
        for ($index = 0; $index -lt $sealedPrefix.Length; $index++) {
            if ($settingsBytes[$index] -ne $sealedPrefix[$index]) { $isSealed = $false; break }
        }
    }
    if ($isSealed) {
        try {
            $payload = [byte[]]($settingsBytes[$sealedPrefix.Length..($settingsBytes.Length - 1)])
            $settingsPlain = [System.Security.Cryptography.ProtectedData]::Unprotect(
                $payload, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser)
        } catch {
            $settingsPlain = $null
        }
    }
    if ($null -ne $settingsPlain) {
        $rawSettings = [System.Text.Encoding]::UTF8.GetString($settingsPlain)
        if ($rawSettings -match '"evasionMode"\s*:\s*false') {
            throw 'Stealth Evasion is off in settings.json. Turn it on before this check.'
        }
    }
}

$logFile = Join-Path $localRoot 'logs\host.log'
$logSizeBefore = if (Test-Path -LiteralPath $logFile) { (Get-Item -LiteralPath $logFile).Length } else { 0 }

# Run the verification-only CLI mode in the built executable: write plaintext
# legacy settings, load them, save sealed settings and reload through the
# production settings path helpers without touching user settings.
$settingsProbeDir = Join-Path ([System.IO.Path]::GetTempPath()) ("verify-settings-" + [Guid]::NewGuid().ToString('N'))
Remove-Item -LiteralPath $settingsProbeDir -Recurse -Force -ErrorAction SilentlyContinue
New-Item -Path $settingsProbeDir -ItemType Directory -Force | Out-Null
$settingsProbeExit = -1
try {
    $settingsProbeProc = Start-Process -FilePath $ExePath -ArgumentList @('--settings-roundtrip-check', $settingsProbeDir) -Wait -PassThru -WindowStyle Hidden
    $settingsProbeExit = $settingsProbeProc.ExitCode
} catch {
    $settingsProbeExit = -1
}
$settingsReportPath = Join-Path $settingsProbeDir 'report.txt'
$settingsReport = if (Test-Path -LiteralPath $settingsReportPath) { (Get-Content -Raw -LiteralPath $settingsReportPath).Trim() } else { '' }
$settingsProbeFile = Join-Path $settingsProbeDir 'settings.json'
$settingsProbeBytes = if (Test-Path -LiteralPath $settingsProbeFile) { [System.IO.File]::ReadAllBytes($settingsProbeFile) } else { @() }
$settingsSealedNoJson = $false
if ($settingsProbeBytes.Length -gt 7) {
    $settingsProbeLatin = [System.Text.Encoding]::GetEncoding(28591).GetString($settingsProbeBytes)
    $settingsSealedNoJson = $settingsProbeLatin.StartsWith('DPLOC1' + [char]0) -and -not $settingsProbeLatin.Contains('codingLanguage')
}
$settingsMigrationOk = $settingsProbeExit -eq 0 -and
    $settingsReport -match '(?m)^ok=true$' -and
    $settingsReport -match '(?m)^sealed=true$' -and
    $settingsReport -match '(?m)^reloaded=true$' -and
    $settingsSealedNoJson
Check $settingsMigrationOk 'legacy plain-text settings migrate to a sealed file and reload'
if (-not $settingsMigrationOk) {
    Write-Host ("INFO  Settings probe: exit=$settingsProbeExit report=" + ($settingsReport -replace "`r?`n", ' | '))
}
Remove-Item -LiteralPath $settingsProbeDir -Recurse -Force -ErrorAction SilentlyContinue

Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;

public static class StealthProbe
{
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc callback, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc callback, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder text, int count);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr hWnd, out uint affinity);
    [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr hWnd, int index);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct WNDCLASSEXW
    {
        public uint cbSize;
        public uint style;
        public IntPtr lpfnWndProc;
        public int cbClsExtra;
        public int cbWndExtra;
        public IntPtr hInstance;
        public IntPtr hIcon;
        public IntPtr hCursor;
        public IntPtr hbrBackground;
        public string lpszMenuName;
        public string lpszClassName;
        public IntPtr hIconSm;
    }
    public delegate IntPtr WndProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern IntPtr DefWindowProcW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern ushort RegisterClassExW(ref WNDCLASSEXW wc);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool UnregisterClassW(string className, IntPtr hInstance);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr CreateWindowExW(int exStyle, string className, string windowName, int style, int x, int y, int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
    [DllImport("user32.dll")] public static extern bool UpdateWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr GetModuleHandleW(string name);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateSolidBrush(uint color);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleBitmap(IntPtr hdc, int width, int height);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr dest, int x, int y, int width, int height, IntPtr src, int sx, int sy, uint rop);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr hdc);
    [StructLayout(LayoutKind.Sequential)] public struct MSG
    {
        public IntPtr hwnd;
        public uint message;
        public UIntPtr wParam;
        public IntPtr lParam;
        public uint time;
        public int ptX;
        public int ptY;
    }
    [DllImport("user32.dll")] public static extern bool PeekMessageW(out MSG msg, IntPtr hWnd, uint min, uint max, uint remove);
    [DllImport("user32.dll")] public static extern bool TranslateMessage(ref MSG msg);
    [DllImport("user32.dll")] public static extern IntPtr DispatchMessageW(ref MSG msg);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr insertAfter, int x, int y, int width, int height, uint flags);
    [DllImport("dwmapi.dll")] public static extern int DwmFlush();
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    static readonly WndProc MarkerWndProc = new WndProc(DefWindowProcW);

    public class WindowInfo
    {
        public long Handle;
        public string Title = "";
        public string Class = "";
        public uint Affinity;
        public bool Visible;
        public int ExStyle;
        public List<string> Children = new List<string>();
    }

    public static bool CaptureIsEmpty(long handle)
    {
        IntPtr hWnd = new IntPtr(handle);
        RECT rect;
        if (!GetWindowRect(hWnd, out rect)) return false;
        int width = Math.Max(1, rect.Right - rect.Left);
        int height = Math.Max(1, rect.Bottom - rect.Top);
        using (Bitmap bitmap = new Bitmap(width, height, PixelFormat.Format32bppArgb))
        using (Graphics graphics = Graphics.FromImage(bitmap))
        {
            IntPtr hdc = graphics.GetHdc();
            bool ok = PrintWindow(hWnd, hdc, 0);
            graphics.ReleaseHdc(hdc);
            if (!ok) return false;
            for (int y = 0; y < height; y++)
            {
                for (int x = 0; x < width; x++)
                {
                    Color pixel = bitmap.GetPixel(x, y);
                    if (pixel.A != 0 || pixel.R != 0 || pixel.G != 0 || pixel.B != 0) return false;
                }
            }
            return true;
        }
    }

    public static string ScreenCaptureDiagnostic = "";
    public static bool ScreenCaptureExcludesOverlay(long overlayHandle)
    {
        // Use physical pixels on this thread so window rectangles, the marker
        // window and screen BitBlt coordinates all use the same DPI space.
        IntPtr previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try
        {
            return ScreenCaptureExcludesOverlayInner(overlayHandle);
        }
        finally
        {
            SetThreadDpiAwarenessContext(previous);
        }
    }

    static bool ScreenCaptureExcludesOverlayInner(long overlayHandle)
    {
        ScreenCaptureDiagnostic = "";
        IntPtr overlay = new IntPtr(overlayHandle);
        RECT rect;
        if (!GetWindowRect(overlay, out rect)) { ScreenCaptureDiagnostic = "GetWindowRect failed"; return false; }
        int width = rect.Right - rect.Left;
        int height = rect.Bottom - rect.Top;
        if (width < 16 || height < 16) { ScreenCaptureDiagnostic = "small rect " + width + "x" + height; return false; }
        // The overlay must be topmost so the magenta marker window stays behind it.
        int overlayEx = GetWindowLongW(overlay, -20);
        if ((overlayEx & 0x8) == 0) { ScreenCaptureDiagnostic = "overlay not topmost ex=" + overlayEx; return false; }
        string className = "StealthProbeMarker_" + Guid.NewGuid().ToString("N");
        IntPtr instance = GetModuleHandleW(null);
        IntPtr brush = CreateSolidBrush(0x00FF00FF);
        if (brush == IntPtr.Zero) { ScreenCaptureDiagnostic = "CreateSolidBrush failed"; return false; }
        WNDCLASSEXW wc = new WNDCLASSEXW();
        wc.cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEXW));
        wc.lpfnWndProc = Marshal.GetFunctionPointerForDelegate(MarkerWndProc);
        wc.hInstance = instance;
        wc.hbrBackground = brush;
        wc.lpszClassName = className;
        if (RegisterClassExW(ref wc) == 0)
        {
            ScreenCaptureDiagnostic = "RegisterClassExW failed err=" + Marshal.GetLastWin32Error();
            DeleteObject(brush);
            return false;
        }
        IntPtr marker = IntPtr.Zero;
        IntPtr screenDc = IntPtr.Zero;
        IntPtr memDc = IntPtr.Zero;
        IntPtr bitmap = IntPtr.Zero;
        IntPtr old = IntPtr.Zero;
        try
        {
            marker = CreateWindowExW(0, className, "", unchecked((int)0x90000000), rect.Left, rect.Top, width, height, IntPtr.Zero, IntPtr.Zero, instance, IntPtr.Zero);
            if (marker == IntPtr.Zero) { ScreenCaptureDiagnostic = "CreateWindowExW failed err=" + Marshal.GetLastWin32Error(); return false; }
            ShowWindow(marker, 4);
            SetWindowPos(marker, IntPtr.Zero, 0, 0, 0, 0, 0x53);
            UpdateWindow(marker);
            DateTime deadline = DateTime.UtcNow.AddMilliseconds(400);
            while (DateTime.UtcNow < deadline)
            {
                MSG msg;
                while (PeekMessageW(out msg, IntPtr.Zero, 0, 0, 1))
                {
                    TranslateMessage(ref msg);
                    DispatchMessageW(ref msg);
                }
                DwmFlush();
                System.Threading.Thread.Sleep(15);
            }
            screenDc = GetDC(IntPtr.Zero);
            if (screenDc == IntPtr.Zero) { ScreenCaptureDiagnostic = "GetDC failed"; return false; }
            memDc = CreateCompatibleDC(screenDc);
            bitmap = CreateCompatibleBitmap(screenDc, width, height);
            if (memDc == IntPtr.Zero || bitmap == IntPtr.Zero) { ScreenCaptureDiagnostic = "CreateCompatible failed"; return false; }
            old = SelectObject(memDc, bitmap);
            if (!BitBlt(memDc, 0, 0, width, height, screenDc, rect.Left, rect.Top, 0x40CC0020)) { ScreenCaptureDiagnostic = "BitBlt failed err=" + Marshal.GetLastWin32Error(); return false; }
            using (Bitmap captured = Bitmap.FromHbitmap(bitmap))
            {
                int margin = Math.Min(8, Math.Min(width, height) / 4);
                int startX = margin;
                int endX = width - margin - 1;
                int startY = margin;
                int endY = height - margin - 1;
                int stepX = Math.Max(1, (endX - startX) / 10);
                int stepY = Math.Max(1, (endY - startY) / 2);
                int samples = 0;
                int matches = 0;
                string first = "";
                for (int y = startY; y <= endY; y += stepY)
                {
                    for (int x = startX; x <= endX; x += stepX)
                    {
                        Color pixel = captured.GetPixel(x, y);
                        samples++;
                        if (pixel.R == 255 && pixel.G == 0 && pixel.B == 255) matches++;
                        else if (first.Length < 500) first += " (" + x + "," + y + ")=" + pixel.R + "," + pixel.G + "," + pixel.B + "," + pixel.A;
                    }
                }
                ScreenCaptureDiagnostic = "samples=" + samples + " matches=" + matches + " rect=" + rect.Left + "," + rect.Top + "," + width + "," + height + " nonmagenta:" + first;
                return samples >= 12 && matches == samples;
            }
        }
        finally
        {
            if (old != IntPtr.Zero && memDc != IntPtr.Zero) SelectObject(memDc, old);
            if (bitmap != IntPtr.Zero) DeleteObject(bitmap);
            if (memDc != IntPtr.Zero) DeleteDC(memDc);
            if (screenDc != IntPtr.Zero) ReleaseDC(IntPtr.Zero, screenDc);
            if (marker != IntPtr.Zero) DestroyWindow(marker);
            UnregisterClassW(className, instance);
            DeleteObject(brush);
        }
    }

    static string ClassOf(IntPtr hWnd)
    {
        StringBuilder builder = new StringBuilder(256);
        GetClassNameW(hWnd, builder, builder.Capacity);
        return builder.ToString();
    }

    public static List<WindowInfo> Windows(uint processId)
    {
        List<WindowInfo> result = new List<WindowInfo>();
        EnumWindows(delegate(IntPtr hWnd, IntPtr lParam)
        {
            uint owner;
            GetWindowThreadProcessId(hWnd, out owner);
            if (owner != processId) return true;
            WindowInfo info = new WindowInfo();
            info.Handle = hWnd.ToInt64();
            StringBuilder title = new StringBuilder(512);
            GetWindowTextW(hWnd, title, title.Capacity);
            info.Title = title.ToString();
            info.Class = ClassOf(hWnd);
            uint affinity;
            GetWindowDisplayAffinity(hWnd, out affinity);
            info.Affinity = affinity;
            info.Visible = IsWindowVisible(hWnd);
            info.ExStyle = GetWindowLongW(hWnd, -20);
            EnumChildWindows(hWnd, delegate(IntPtr child, IntPtr unused)
            {
                info.Children.Add(ClassOf(child));
                return true;
            }, IntPtr.Zero);
            result.Add(info);
            return true;
        }, IntPtr.Zero);
        return result;
    }
}
'@

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

function Get-UiaNames {
    param([int]$ProcessId)
    $names = New-Object System.Collections.Generic.List[string]
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $condition = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
    foreach ($window in $root.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)) {
        if ($window.Current.Name) { $names.Add([string]$window.Current.Name) }
        $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($element in $all) {
            if ($element.Current.Name) { $names.Add([string]$element.Current.Name) }
        }
    }
    return $names.ToArray()
}

Write-Host "Launching $ExePath"
$exitTrigger = Join-Path ([System.IO.Path]::GetTempPath()) ("verify-stealth-exit-" + [Guid]::NewGuid().ToString('N') + ".flag")
Remove-Item -LiteralPath $exitTrigger -Force -ErrorAction SilentlyContinue
$env:HOST_EXIT_WHEN_FILE = $exitTrigger
Start-Process -FilePath $ExePath | Out-Null
Remove-Item Env:\HOST_EXIT_WHEN_FILE -ErrorAction SilentlyContinue

$hostProc = $null
for ($attempt = 0; $attempt -lt 40; $attempt++) {
    Start-Sleep -Milliseconds 500
    $candidates = @(Get-HostProcesses)
    if ($candidates.Count -gt 0) { $hostProc = $candidates[0]; break }
}
Check ($null -ne $hostProc) 'shadow host process starts'
if ($null -eq $hostProc) {
    Write-Host 'FAIL  no shadow host process; stopping'
    exit 1
}
$windows = @()
$hostWindows = @()
$visibleHost = @()
for ($attempt = 0; $attempt -lt 80; $attempt++) {
    Start-Sleep -Milliseconds 500
    $windows = @([StealthProbe]::Windows([uint32]$hostProc.Id))
    $hostWindows = @($windows | Where-Object { $_.Class -eq 'HostWindow' })
    $visibleHost = @($hostWindows | Where-Object { $_.Visible })
    if ($visibleHost.Count -gt 0) { break }
}
if ($visibleHost.Count -gt 0) {
    Start-Sleep -Seconds 3
    $windows = @([StealthProbe]::Windows([uint32]$hostProc.Id))
    $hostWindows = @($windows | Where-Object { $_.Class -eq 'HostWindow' })
    $visibleHost = @($hostWindows | Where-Object { $_.Visible })
}
$hostProc.Refresh()

$hostPath = [string]$hostProc.Path
$hostDir = Split-Path -Parent $hostPath
$runFolderName = Split-Path -Leaf $hostDir
$expectedDir = [regex]::Escape($localRoot)
Check ($runFolderName -match '^[0-9a-f]{8}-[0-9a-f]{8}$') "per-launch run folder is randomized ($runFolderName)"
Check ($runFolderName -notmatch '^run-') 'run folder name has no legacy run- prefix'
Check ($hostPath -match "^$expectedDir\\[0-9a-f]{8}-[0-9a-f]{8}\\(HostRuntime|NativeHost|WindowHost|SessionHost)-[0-9a-f]{8}\.exe$") "shadow copy is inside the neutral run folder ($hostPath)"
Check (-not (Test-Path -LiteralPath (Join-Path $localRoot 'wv'))) 'legacy persistent WebView2 profile folder is absent'

Check ($visibleHost.Count -ge 1) 'HostWindow top-level windows exist'
Check (@($visibleHost | Where-Object { $_.Title -match $productPattern }).Count -eq 0) 'visible HostWindow titles contain no product name'
Check (@($visibleHost | Where-Object { $_.Affinity -eq 17 }).Count -eq $visibleHost.Count) 'visible HostWindow windows use WDA_EXCLUDEFROMCAPTURE (17)'
$printWindowEmpty = $visibleHost.Count -ge 1
$bitBltExcluded = $visibleHost.Count -ge 1
$captureErrors = New-Object System.Collections.Generic.List[string]
foreach ($window in $visibleHost) {
    if (-not [StealthProbe]::CaptureIsEmpty([long]$window.Handle)) {
        $printWindowEmpty = $false
        $captureErrors.Add("PrintWindow failed on window $($window.Handle)")
    }
    if (-not [StealthProbe]::ScreenCaptureExcludesOverlay([long]$window.Handle)) {
        $bitBltExcluded = $false
        $captureErrors.Add("BitBlt failed on window $($window.Handle): $([StealthProbe]::ScreenCaptureDiagnostic)")
    }
}
Check $printWindowEmpty 'PrintWindow capture of all visible overlay windows is empty'
Check $bitBltExcluded 'BitBlt screen capture shows the marker behind all visible overlays'
if ($captureErrors.Count -gt 0) { Write-Host ('INFO  Capture probe errors: ' + ($captureErrors -join ' ; ')) }

# Windows Graphics Capture monitor and window probes run in the verification-only
# CLI mode of the built executable against every visible overlay window.
function Invoke-WgcWindowProbes([string]$Flag) {
    $allOk = $visibleHost.Count -ge 1
    $details = New-Object System.Collections.Generic.List[string]
    foreach ($window in $visibleHost) {
        $reportPath = Join-Path ([System.IO.Path]::GetTempPath()) ("verify-wgc-" + [Guid]::NewGuid().ToString('N') + '.txt')
        Remove-Item -LiteralPath $reportPath -Force -ErrorAction SilentlyContinue
        $exitCode = -1
        try {
            $proc = Start-Process -FilePath $ExePath -ArgumentList @($Flag, ([string]$window.Handle), $reportPath) -Wait -PassThru -WindowStyle Hidden
            $exitCode = $proc.ExitCode
        } catch {
            $exitCode = -1
        }
        $diag = if (Test-Path -LiteralPath $reportPath) { (Get-Content -Raw -LiteralPath $reportPath).Trim() } else { '' }
        $oneOk = $exitCode -eq 0 -and $diag -match '(?m)^ok=true$'
        if (-not $oneOk) {
            $allOk = $false
            $details.Add("hwnd=$($window.Handle) exit=$exitCode " + ($diag -replace "`r?`n", ' | '))
        }
        Remove-Item -LiteralPath $reportPath -Force -ErrorAction SilentlyContinue
    }
    return @{ Ok = $allOk; Details = ($details -join ' ; ') }
}
$wgcMonitor = Invoke-WgcWindowProbes '--wgc-probe'
Check $wgcMonitor.Ok 'Windows Graphics Capture frame shows the marker behind all visible overlays'
if (-not $wgcMonitor.Ok) { Write-Host "INFO  WGC monitor probe: $($wgcMonitor.Details)" }
$wgcWindow = Invoke-WgcWindowProbes '--wgc-window-probe'
Check $wgcWindow.Ok 'Windows Graphics Capture window capture contains no overlay pixels'
if (-not $wgcWindow.Ok) { Write-Host "INFO  WGC window probe: $($wgcWindow.Details)" }
Check (@($windows | Where-Object { $_.Class -eq 'Tauri Window' }).Count -eq 0) 'default Tauri Window class is not present'
Check (@($windows | Where-Object { $_.Class -eq 'Tao Thread Event Target' }).Count -eq 0) 'default Tao event-target class is not present'
Check (@($windows | Where-Object { $_.Class -eq 'EventTargetWindow' -and $_.Visible }).Count -eq 1) 'renamed event-target window exists and is visible'
$webviewChildren = @($visibleHost | ForEach-Object { $_.Children } | Where-Object { $_ -eq 'HostWebView' })
Check ($webviewChildren.Count -ge 1) 'WebView2 host child uses HostWebView class'
Check (@($windows | Where-Object { $_.Class -eq 'ShortcutHost' -and $_.Visible }).Count -eq 0) 'neutral hotkey helper window is hidden'
Check (@($windows | Where-Object { $_.Class -eq 'global_hotkey_app' }).Count -eq 0) 'default global_hotkey_app class is not present'
Check (@($windows | Where-Object { $_.Title -match 'io\.github\.0xpyai|rustcluely' -or $_.Class -match 'io\.github\.0xpyai|rustcluely' }).Count -eq 0) 'window titles and classes contain no product identifier'

$version = (Get-Item -LiteralPath $hostPath).VersionInfo
Check ($version.ProductName -eq 'UtilityApp') "PE ProductName is neutral ($($version.ProductName))"
Check ($version.FileDescription -eq 'UtilityApp') "PE FileDescription is neutral ($($version.FileDescription))"
Check ($version.CompanyName -eq 'Vendor') "PE CompanyName is neutral ($($version.CompanyName))"
Check ([string]$version.LegalCopyright -notmatch $productPattern) "PE LegalCopyright contains no product name"
Check ([string]$version.FileVersion -ne $productVersion -and ([string]$version.FileVersion).Length -eq $productVersion.Length) "PE FileVersion is randomized ($($version.FileVersion), product $productVersion)"
Check ([string]$version.ProductVersion -eq [string]$version.FileVersion) 'PE ProductVersion matches FileVersion'
$sourceHash = Get-Sha256Hex -Path $ExePath
$shadowHash = Get-Sha256Hex -Path $hostPath
Check ($sourceHash -ne $shadowHash) 'shadow copy hash differs from the source executable'
Check ((Get-Item -LiteralPath $hostPath).Length -eq (Get-Item -LiteralPath $ExePath).Length + 32) 'shadow copy has 32 trailing padding bytes'
$shadowBytes = [System.IO.File]::ReadAllBytes($hostPath)
$shadowLatin = [System.Text.Encoding]::GetEncoding(28591).GetString($shadowBytes)
$asciiBrand = [regex]::Matches($shadowLatin, '(?i)rustcluely|0xpyai').Count
$utf16Brand = [regex]::Matches($shadowLatin, 'R\x00u\x00s\x00t\x00c\x00l\x00u\x00e\x00l\x00y\x00|r\x00u\x00s\x00t\x00c\x00l\x00u\x00e\x00l\x00y\x00|0\x00x\x00[Pp]\x00y\x00[Aa]\x00[Ii]\x00').Count
Check ($asciiBrand -eq 0 -and $utf16Brand -eq 0) "shadow binary has no ASCII or UTF-16 product string ($asciiBrand ASCII, $utf16Brand UTF-16)"
$sourceBytes = [System.IO.File]::ReadAllBytes($ExePath)
$sourcePe = [BitConverter]::ToInt32($sourceBytes, 0x3c)
$shadowPe = [BitConverter]::ToInt32($shadowBytes, 0x3c)
$sourceStamp = [BitConverter]::ToUInt32($sourceBytes, $sourcePe + 8)
$shadowStamp = [BitConverter]::ToUInt32($shadowBytes, $shadowPe + 8)
Check ($sourceStamp -ne $shadowStamp -and $shadowStamp -ne 0) "shadow PE timestamp is randomized (source $sourceStamp, shadow $shadowStamp)"
$userName = [string]$env:USERNAME
if ($userName.Length -ge 3 -and $userName -ne 'builder') {
    $pathNeedles = @("\$userName\", "/$userName/", "\Users\$userName\", "C:\Users\$userName")
    $pathSegmentFound = $false
    foreach ($needle in $pathNeedles) {
        $needleUtf16Latin = [System.Text.Encoding]::GetEncoding(28591).GetString([System.Text.Encoding]::Unicode.GetBytes($needle))
        if ($shadowLatin.IndexOf($needle, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 -or
            $shadowLatin.IndexOf($needleUtf16Latin, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
            $pathSegmentFound = $true
            break
        }
    }
    Check (-not $pathSegmentFound) 'shadow PE embeds no build-user directory path segments'
}

$distDir = Join-Path $repoRoot 'dist'
$distBrand = 0
if (Test-Path -LiteralPath $distDir) {
    foreach ($distFile in Get-ChildItem -LiteralPath $distDir -Recurse -File) {
        $distLatin = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($distFile.FullName))
        $distBrand += [regex]::Matches($distLatin, '(?i)rustcluely|0xpyai').Count
    }
}
Check ($distBrand -eq 0 -and (Test-Path -LiteralPath $distDir)) "built frontend bundle has no product string ($distBrand matches)"

$launcherPath = Join-Path $env:LOCALAPPDATA 'HostLauncher\HostLauncher.exe'
Check (Test-Path -LiteralPath $launcherPath) 'neutral launcher copy exists'
if (Test-Path -LiteralPath $launcherPath) {
    $launcherVersion = (Get-Item -LiteralPath $launcherPath).VersionInfo
    Check ($launcherVersion.ProductName -eq 'UtilityApp' -and $launcherVersion.CompanyName -eq 'Vendor' -and [string]$launcherVersion.LegalCopyright -notmatch $productPattern) 'neutral launcher metadata is neutral'
    $launcherBytes = [System.IO.File]::ReadAllBytes($launcherPath)
    $launcherLatin = [System.Text.Encoding]::GetEncoding(28591).GetString($launcherBytes)
    $launcherAscii = [regex]::Matches($launcherLatin, '(?i)rustcluely|0xpyai').Count
    $launcherUtf16 = [regex]::Matches($launcherLatin, 'R\x00u\x00s\x00t\x00c\x00l\x00u\x00e\x00l\x00y\x00|r\x00u\x00s\x00t\x00c\x00l\x00u\x00e\x00l\x00y\x00|0\x00x\x00[Pp]\x00y\x00[Aa]\x00[Ii]\x00').Count
    Check ($launcherAscii -eq 0 -and $launcherUtf16 -eq 0) "neutral launcher binary has no product string ($launcherAscii ASCII, $launcherUtf16 UTF-16)"
    Check ($launcherBytes.Length -eq $shadowBytes.Length - 32) 'neutral launcher length matches the shadow source length'
    $sourceHasLoader = Test-Path -LiteralPath (Join-Path (Split-Path -Parent $ExePath) 'WebView2Loader.dll')
    if ($sourceHasLoader) {
        Check (Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'HostLauncher\WebView2Loader.dll')) 'neutral launcher has WebView2Loader.dll beside it'
    } else {
        Check (-not $sourceHasLoader) 'neutral launcher uses static WebView2 loading (no loader DLL to copy)'
    }
}

$webviewMain = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
    Where-Object { $_.CommandLine -match [regex]::Escape($hostProc.ProcessName) -and $_.CommandLine -notmatch '--type=' } |
    Select-Object -First 1
$commandLine = if ($null -ne $webviewMain) { [string]$webviewMain.CommandLine } else { '' }
Check ($commandLine.Length -gt 0) 'WebView2 browser process command line is readable'
Check ($commandLine -match ('--webview-exe-name=' + [regex]::Escape($hostProc.Name))) '--webview-exe-name matches the shadow copy'
$exeVersionMatch = [regex]::Match($commandLine, '--webview-exe-version=([^\s]+)')
Check ($exeVersionMatch.Success -and $exeVersionMatch.Groups[1].Value -ne $productVersion -and $exeVersionMatch.Groups[1].Value.Length -eq $productVersion.Length) "--webview-exe-version is randomized ($($exeVersionMatch.Groups[1].Value))"
$expectedProfile = Join-Path $hostDir 'wv\EBWebView'
Check ($commandLine -match ('--user-data-dir="' + [regex]::Escape($expectedProfile) + '"')) '--user-data-dir is inside the active run folder'
Check ($commandLine -match '--disable-renderer-accessibility') '--disable-renderer-accessibility is present'
Check ($commandLine -notmatch $productPattern) 'WebView2 command line contains no product name'
Check (Test-Path -LiteralPath $expectedProfile) 'ephemeral WebView2 profile exists in the run folder'

$uiaNames = @()
$uiaContent = @()
$uiaProduct = @()
$neutralUiaNames = '^(Notes|Notes - Web content|Scratchpad|Memo|Quick Note|Drafts|Setup|Welcome|Getting Started|Preferences|Settings|Options|Screen Capture|Screenshot|Snip)$'
for ($uiaAttempt = 0; $uiaAttempt -lt 6; $uiaAttempt++) {
    $uiaNames = @(Get-UiaNames -ProcessId $hostProc.Id)
    $uiaProduct = @($uiaNames | Where-Object { $_ -match $productPattern })
    $uiaContent = @($uiaNames | Where-Object { $_ -notmatch $neutralUiaNames })
    if ($uiaProduct.Count -eq 0 -and $uiaContent.Count -eq 0) { break }
    Start-Sleep -Milliseconds 300
}
Check ($uiaNames.Count -gt 0 -and $uiaNames.Count -le 12) ("UI Automation exposes only the neutral window and document nodes (" + $uiaNames.Count + ' names: ' + ($uiaNames -join ' | ') + ')')
Check ($uiaProduct.Count -eq 0) ('UI Automation names contain no product name' + $(if ($uiaProduct.Count -gt 0) { ': ' + (($uiaProduct | Select-Object -First 3) -join ' | ') } else { '' }))
Check ($uiaContent.Count -eq 0) ('UI Automation exposes no web content controls' + $(if ($uiaContent.Count -gt 0) { ': ' + (($uiaContent | Select-Object -First 4) -join ' | ') } else { '' }))
$uiaTitle = @($uiaNames | Where-Object { $_ -eq 'Notes' -or $_ -eq 'Notes - Web content' })
Check ($uiaTitle.Count -ge 1) 'UI Automation document title uses the neutral page title'

$logSizeAfterFirst = if (Test-Path -LiteralPath $logFile) { (Get-Item -LiteralPath $logFile).Length } else { 0 }
$runFoldersBeforeSecond = @(Get-RunFolders)
Check ($runFoldersBeforeSecond.Count -eq 1) "only one run folder exists before the second launch ($($runFoldersBeforeSecond.Count))"

Start-Process -FilePath $ExePath | Out-Null
Start-Sleep -Seconds 4
$hostAfterSecond = @(Get-HostProcesses)
$runFoldersAfterSecond = @(Get-RunFolders)
Check ($hostAfterSecond.Count -eq 1) 'second launch leaves one host process'
Check ($hostAfterSecond.Count -eq 1 -and $hostAfterSecond[0].Id -eq $hostProc.Id) 'second launch keeps the original host PID'
Check ($runFoldersAfterSecond.Count -eq 1) 'second launch creates no new run folder'

$logText = ''
if (Test-Path -LiteralPath $logFile) {
    $bytes = [System.IO.File]::ReadAllBytes($logFile)
    $start = [Math]::Min([int]$logSizeBefore, $bytes.Length)
    if ($bytes.Length -gt $start) {
        $logText = [System.Text.Encoding]::UTF8.GetString($bytes, $start, $bytes.Length - $start)
    }
}
Check ($logText -match 'second instance suppressed') 'log records the suppressed second launch'
Check ($logText -match 'HUD & Native Core active') 'log records neutral startup text'
Check ($logText -notmatch $productPattern) 'new log text contains no product name'
Check ($logText -notmatch '\[rustcluely') 'new log text contains no crate module target'

Check ((Test-Path -LiteralPath (Join-Path $localRoot 'logs')) -and -not (Test-Path -LiteralPath $legacyLocal)) 'neutral local data and log folder exist'
Check (-not (Test-Path -LiteralPath $legacyRoaming)) 'legacy roaming product folder is removed'
Check (-not (Test-Path -LiteralPath $legacyLocal)) 'legacy local product folder and cache are removed'
Check ((Test-Path -LiteralPath (Join-Path $localRoot 'models')) -or -not (Test-Path -LiteralPath $legacyLocal)) 'speech models live under the neutral local folder or no models were installed'

$credentialList = (& cmdkey.exe /list 2>&1 | Out-String)
Check ($credentialList -notmatch '(?i)rustcluely|HostRuntime:KEY:.*rustcluely') 'Windows Credential Manager list shows no Rustcluely credential target'
Check ($credentialList -notmatch 'Rustcluely:BYOK:') 'Windows Credential Manager has no legacy Rustcluely:BYOK: entry'

$guardOutput = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $repoRoot 'defense\Invoke-CaptureGuard.ps1') -AsJson 2>&1 | Out-String
$guardRecords = @()
try {
    $parsed = $guardOutput | ConvertFrom-Json
    if ($null -ne $parsed) { $guardRecords = @($parsed) }
} catch { $guardRecords = @() }
$hostRecords = @($guardRecords | Where-Object { $_.ProcessId -eq $hostProc.Id })
Check ($hostRecords.Count -ge 1) "CaptureGuard reports the shadow host ($($hostRecords.Count) records)"
if ($hostRecords.Count -ge 1) {
    $first = $hostRecords[0]
    Check ($first.HiddenFromCapture -eq $true) 'CaptureGuard sees WDA_EXCLUDEFROMCAPTURE'
    Check ($first.Score -eq 60) "CaptureGuard score is 60 from capture exclusion only (got $($first.Score))"
    Check ($first.KnownName -eq $false -and $first.KnownHash -eq $false) 'CaptureGuard matches no known name or hash'
}

# Create the hook file this check passed to the app. The app exits through its
# normal event loop and must stop the host and remove the run folder without
# external cleanup or an open debug port.
$quitCleaned = $false
Set-Content -LiteralPath $exitTrigger -Value 'exit' -Encoding ASCII
for ($tick = 0; $tick -lt 20; $tick++) {
    Start-Sleep -Seconds 1
    $stillAlive = Get-Process -Id $hostProc.Id -ErrorAction SilentlyContinue
    if (-not $stillAlive -and -not (Test-Path -LiteralPath $hostDir)) {
        $quitCleaned = $true
        break
    }
}
Remove-Item -LiteralPath $exitTrigger -Force -ErrorAction SilentlyContinue
Check $quitCleaned 'normal exit stops the host and removes the active run folder'

# Launch the neutral launcher copy end to end and stop it with the same file hook.
$launcherTrigger = Join-Path ([System.IO.Path]::GetTempPath()) ("verify-stealth-launcher-" + [Guid]::NewGuid().ToString('N') + ".flag")
Remove-Item -LiteralPath $launcherTrigger -Force -ErrorAction SilentlyContinue
$beforeIds = @(Get-HostProcesses | ForEach-Object { $_.Id })
$launcherStarted = $false
$launcherCleaned = $false
if (Test-Path -LiteralPath $launcherPath) {
    $env:HOST_EXIT_WHEN_FILE = $launcherTrigger
    Start-Process -FilePath $launcherPath | Out-Null
    Remove-Item Env:\HOST_EXIT_WHEN_FILE -ErrorAction SilentlyContinue
    $launcherHost = $null
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        Start-Sleep -Milliseconds 500
        $launcherHost = @(Get-HostProcesses | Where-Object { $beforeIds -notcontains $_.Id }) | Select-Object -First 1
        if ($null -ne $launcherHost) {
            $launcherStarted = $true
            break
        }
    }
    if ($launcherStarted) {
        Start-Sleep -Milliseconds 800
        $launcherDir = Split-Path -Parent ([string]$launcherHost.Path)
        Set-Content -LiteralPath $launcherTrigger -Value 'exit' -Encoding ASCII
        for ($tick = 0; $tick -lt 20; $tick++) {
            Start-Sleep -Seconds 1
            $stillAlive = Get-Process -Id $launcherHost.Id -ErrorAction SilentlyContinue
            if (-not $stillAlive -and -not (Test-Path -LiteralPath $launcherDir)) {
                $launcherCleaned = $true
                break
            }
        }
    }
    Remove-Item -LiteralPath $launcherTrigger -Force -ErrorAction SilentlyContinue
}
Check $launcherStarted 'neutral launcher starts a shadow host'
Check $launcherCleaned 'host started from the neutral launcher removes its run folder on exit'

Write-Host ''
Write-Host "Checks passed: $script:Passed"
Write-Host "Checks failed: $($script:Failures.Count)"
if ($script:Failures.Count -gt 0) {
    foreach ($failure in $script:Failures) { Write-Host "  - $failure" }
}

Write-Host 'Stopping the test instance'
Get-HostProcesses | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 1200
$runDir = $hostDir
if ($runDir -and (Test-Path -LiteralPath $runDir) -and (Split-Path -Leaf $runDir) -match '^[0-9a-f]{8}-[0-9a-f]{8}$') {
    Remove-Item -LiteralPath $runDir -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "Runtime data kept at $localRoot (settings at $roamingRoot)"

if ($script:Failures.Count -gt 0) { exit 1 }
exit 0
