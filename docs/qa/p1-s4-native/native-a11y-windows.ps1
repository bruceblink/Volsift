param(
    [Parameter(Mandatory=$true)][ValidateSet("list","invoke","activate-window","key","capture")][string]$Action,
    [Parameter(Mandatory=$true)][int]$ProcessId,
    [string]$Identifier = ""
)
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$owner = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
$windows = @($root.FindAll([System.Windows.Automation.TreeScope]::Children, $owner) |
    Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Window -and -not $_.Current.IsOffscreen })
if ($windows.Count -eq 0) { [Console]::Error.WriteLine("No accessible test window"); exit 3 }
if ($windows.Count -ne 1) { throw "Expected exactly one accessible test window" }
$window = $windows[0]
if ($Action -in @("activate-window", "key", "capture")) {
    Add-Type -AssemblyName System.Drawing
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class VolsiftNativeWindow {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT point);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
}
"@
    $handle = [IntPtr]$window.Current.NativeWindowHandle
    [uint32]$ownerId = 0
    if ($handle -eq [IntPtr]::Zero -or
        [VolsiftNativeWindow]::GetWindowThreadProcessId($handle, [ref]$ownerId) -eq 0 -or
        $ownerId -ne $ProcessId) { throw "Wrong native window owner" }
    function Assert-Foreground {
        if ([VolsiftNativeWindow]::GetForegroundWindow() -ne $handle) {
            throw "Fixture is not the foreground native window"
        }
    }
    if ($Action -eq "activate-window") {
        if ([VolsiftNativeWindow]::GetForegroundWindow() -ne $handle) {
            [void][VolsiftNativeWindow]::SetForegroundWindow($handle)
            Start-Sleep -Milliseconds 200
        }
        Assert-Foreground
        ConvertTo-Json -InputObject @{after=@{pid=$ProcessId;frontmost_pid=$ProcessId;application_active=$true;window_focused=$true}} -Compress
        exit 0
    }
    # Session input/capture only on disposable hosted Windows runners.
    if ($env:GITHUB_ACTIONS -ne "true" -or $env:RUNNER_ENVIRONMENT -ne "github-hosted" -or
        $env:RUNNER_OS -ne "Windows") { throw "Keyboard/capture requires a disposable hosted runner" }
    Assert-Foreground
    if ($Action -eq "key") {
        $keys = @{down=0x28;up=0x26;enter=0x0d;escape=0x1b}
        if (-not $keys.ContainsKey($Identifier)) { throw "Unexpected keyboard action" }
        [byte]$code = $keys[$Identifier]
        [uint32]$flags = if ($Identifier -in @("up","down")) { 1 } else { 0 }
        [VolsiftNativeWindow]::keybd_event($code, 0, $flags, [UIntPtr]::Zero)
        [VolsiftNativeWindow]::keybd_event($code, 0, ($flags -bor 2), [UIntPtr]::Zero)
        Assert-Foreground
        Write-Output "keyed"
        exit 0
    }
    if ($Action -eq "capture") {
        if (-not [IO.Path]::IsPathRooted($Identifier) -or (Test-Path -LiteralPath $Identifier)) {
            throw "Capture output must be a new absolute path"
        }
        [void][VolsiftNativeWindow]::SetProcessDPIAware()
        $rect = [VolsiftNativeWindow+RECT]::new()
        if (-not [VolsiftNativeWindow]::GetWindowRect($handle, [ref]$rect)) { throw "No native window bounds" }
        $width = $rect.Right - $rect.Left
        $height = $rect.Bottom - $rect.Top
        $client = [VolsiftNativeWindow+RECT]::new()
        if (-not [VolsiftNativeWindow]::GetClientRect($handle, [ref]$client)) {
            throw "No native client bounds"
        }
        $dpi = [VolsiftNativeWindow]::GetDpiForWindow($handle)
        if ($dpi -eq 0) { throw "No window DPI" }
        $clientWidth = $client.Right - $client.Left
        $clientHeight = $client.Bottom - $client.Top
        if ($clientWidth -le 0 -or $clientHeight -le 0 -or $clientWidth -gt $width -or $clientHeight -gt $height) {
            throw "Invalid native client dimensions"
        }
        if ($width -lt 600 -or $height -lt 400 -or $width -gt 8192 -or $height -gt 8192) { throw "Invalid window dimensions" }
        $bitmap = [System.Drawing.Bitmap]::new($width, $height)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        try {
            $dc = $graphics.GetHdc()
            try { $ok = [VolsiftNativeWindow]::PrintWindow($handle, $dc, 2) }
            finally { $graphics.ReleaseHdc($dc) }
            Assert-Foreground
            function Measure-Colors {
                $colors = [System.Collections.Generic.HashSet[int]]::new()
                for ($y=1; $y -le 15; $y++) {
                    for ($x=1; $x -le 15; $x++) {
                        $color = $bitmap.GetPixel([int]($width*$x/16), [int]($height*$y/16))
                        [void]$colors.Add(($color.R -band 248)*65536 + ($color.G -band 248)*256 + ($color.B -band 248))
                    }
                }
                return $colors.Count
            }
            $colors = Measure-Colors
            $method = "Windows owned-window PrintWindow"
            if (-not $ok -or $colors -lt 5) {
                # Some GPU surfaces are not rendered by PrintWindow. Capture
                # only the fully visible, foreground fixture rectangle on
                # this disposable hosted desktop, never another window.
                Add-Type -AssemblyName System.Windows.Forms
                $screen = [System.Windows.Forms.Screen]::FromHandle($handle).Bounds
                if ($rect.Left -lt $screen.Left -or $rect.Top -lt $screen.Top -or
                    $rect.Right -gt $screen.Right -or $rect.Bottom -gt $screen.Bottom) {
                    throw "PrintWindow failed and fixture is not fully visible"
                }
                Assert-Foreground
                for ($y=1; $y -le 7; $y++) {
                    for ($x=1; $x -le 7; $x++) {
                        $point = [VolsiftNativeWindow+POINT]::new()
                        $point.X = $rect.Left + [int]($width*$x/8)
                        $point.Y = $rect.Top + [int]($height*$y/8)
                        $hit = [VolsiftNativeWindow]::WindowFromPoint($point)
                        if ([VolsiftNativeWindow]::GetAncestor($hit, 2) -ne $handle) {
                            throw "Fixture rectangle is occluded; refusing capture"
                        }
                    }
                }
                $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, [System.Drawing.Size]::new($width,$height))
                Assert-Foreground
                $colors = Measure-Colors
                $method = "Windows foreground fixture rectangle"
            }
            if ($colors -lt 5) { throw "Blank native window capture" }
            $bitmap.Save($Identifier, [System.Drawing.Imaging.ImageFormat]::Png)
            ConvertTo-Json -InputObject @{pid=$ProcessId;width=$width;height=$height;method=$method;sample_colors=$colors;client_width=$clientWidth;client_height=$clientHeight;window_dpi=$dpi} -Compress
        } finally {
            $graphics.Dispose()
            $bitmap.Dispose()
        }
        exit 0
    }
}
$elements = $windows[0].FindAll([System.Windows.Automation.TreeScope]::Descendants,
    [System.Windows.Automation.Condition]::TrueCondition)
if ($elements.Count -gt 8192) { throw "Accessibility node budget exceeded" }
$rows = @()
$matches = @()
foreach ($element in $elements) {
    $current = $element.Current
    if ($current.ProcessId -ne $ProcessId -or [string]::IsNullOrEmpty($current.AutomationId)) { continue }
    $row = @{id=$current.AutomationId;labels=@($current.Name);enabled=$current.IsEnabled;role=$current.ControlType.ProgrammaticName}
    if ($current.AutomationId -ceq "findings-list" -or $current.AutomationId.StartsWith("finding-detail-")) {
        $rect = $current.BoundingRectangle
        if (-not $rect.IsEmpty -and -not [double]::IsNaN($rect.X) -and -not [double]::IsInfinity($rect.X) -and
            -not [double]::IsNaN($rect.Y) -and -not [double]::IsInfinity($rect.Y) -and
            -not [double]::IsNaN($rect.Width) -and -not [double]::IsInfinity($rect.Width) -and
            -not [double]::IsNaN($rect.Height) -and -not [double]::IsInfinity($rect.Height)) {
            $row.bounds = @($rect.X, $rect.Y, $rect.Width, $rect.Height)
        }
        $row.offscreen = $current.IsOffscreen
    }
    $rows += $row
    if ($current.AutomationId -ceq $Identifier) { $matches += $element }
}
if ($Action -eq "invoke") {
    if ($matches.Count -ne 1 -or -not $matches[0].Current.IsEnabled) { throw "Missing, ambiguous, or disabled action" }
    $pattern = $matches[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
    Write-Output "invoked"
} else {
    $focusedId = ""
    $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($null -ne $focused -and $focused.Current.ProcessId -eq $ProcessId) {
        $focusedId = $focused.Current.AutomationId
    }
    ConvertTo-Json -InputObject @{pid=$ProcessId;nodes=@($rows);focused_id=$focusedId} -Depth 5 -Compress
}
