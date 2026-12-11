param(
    [Parameter(Mandatory=$true)][string]$Receipt,
    [Parameter(Mandatory=$true)][string]$Driver,
    [Parameter(Mandatory=$true)][string]$Binary,
    [Parameter(Mandatory=$true)][string]$Helper,
    [Parameter(Mandatory=$true)][string]$Output
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true" -or $env:RUNNER_ENVIRONMENT -ne "github-hosted" -or
    $env:RUNNER_OS -ne "Windows") { throw "Display preparation requires a disposable hosted Windows runner" }
if (-not [IO.Path]::IsPathRooted($Receipt) -or (Test-Path -LiteralPath $Receipt)) {
    throw "Display receipt must be a new absolute path"
}
# Native display modes already advertised by the driver. Do not install
# drivers, use unsafe modes, or update the registry. Preserve the exact
# original DEVMODE, including refresh rate, for restoration.
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class VolsiftDisplayMode {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    public struct DEVMODE {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string dmDeviceName;
        public ushort dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra;
        public uint dmFields;
        public int dmPositionX, dmPositionY;
        public uint dmDisplayOrientation, dmDisplayFixedOutput;
        public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string dmFormName;
        public ushort dmLogPixels;
        public uint dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
        public uint dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2;
        public uint dmPanningWidth, dmPanningHeight;
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    public struct DISPLAY_DEVICE {
        public uint cb;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string DeviceName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=128)] public string DeviceString;
        public uint StateFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=128)] public string DeviceID;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=128)] public string DeviceKey;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    // Pass the real null pointer from managed C#, not PowerShell's
    // string conversion of $null. Select the single attached primary
    // device and use its exact name for every subsequent mode call.
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, EntryPoint="EnumDisplayDevicesW")]
    private static extern bool EnumDisplayDevices(string device, uint index, ref DISPLAY_DEVICE data, uint flags);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, EntryPoint="EnumDisplaySettingsW")]
    public static extern bool EnumDisplaySettings(string device, int mode, ref DEVMODE data);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, EntryPoint="ChangeDisplaySettingsExW")]
    private static extern int ChangeDisplaySettingsEx(string device, ref DEVMODE data, IntPtr window, uint flags, IntPtr param);
    public static int ChangeMode(string device, ref DEVMODE data, uint flags) {
        if (String.IsNullOrEmpty(device) || (flags != 0 && flags != 2))
            throw new InvalidOperationException("Only temporary mode changes and CDS_TEST are allowed");
        // The managed structure has no trailing driver-private buffer.
        // Never advertise one to the native API.
        data.dmSize = (ushort)Marshal.SizeOf(typeof(DEVMODE));
        data.dmDriverExtra = 0;
        return ChangeDisplaySettingsEx(device, ref data, IntPtr.Zero, flags, IntPtr.Zero);
    }
    public static DISPLAY_DEVICE[] AttachedDevices() {
        if (Marshal.SizeOf(typeof(DISPLAY_DEVICE)) != 840)
            throw new InvalidOperationException("Unexpected DISPLAY_DEVICEW ABI");
        var devices = new System.Collections.Generic.List<DISPLAY_DEVICE>();
        for (uint index=0; index<64; index++) {
            var d = new DISPLAY_DEVICE();
            d.cb = (uint)Marshal.SizeOf(typeof(DISPLAY_DEVICE));
            if (!EnumDisplayDevices(null, index, ref d, 0)) break;
            if ((d.StateFlags & 1) != 0) devices.Add(d);
        }
        return devices.ToArray();
    }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll", ExactSpelling=true)] public static extern bool SystemParametersInfoW(uint action, uint param, out RECT rect, uint flags);
    public static DEVMODE NewMode() {
        if (Marshal.SizeOf(typeof(DEVMODE)) != 220) throw new InvalidOperationException("Unexpected DEVMODEW ABI");
        return new DEVMODE { dmSize=(ushort)220 };
    }
}
"@
[void][VolsiftDisplayMode]::SetProcessDPIAware()
function Read-CurrentMode {
    $m = [VolsiftDisplayMode]::NewMode()
    if (-not [VolsiftDisplayMode]::EnumDisplaySettings($script:deviceName, -1, [ref]$m)) {
        throw "Unable to query current native display mode for the selected primary device"
    }
    return $m
}
function Mode-Data($m) {
    return @{width=$m.dmPelsWidth; height=$m.dmPelsHeight; frequency=$m.dmDisplayFrequency;
             bits_per_pixel=$m.dmBitsPerPel; orientation=$m.dmDisplayOrientation;
             display_flags=$m.dmDisplayFlags; position_x=$m.dmPositionX; position_y=$m.dmPositionY}
}
function Same-Mode($a, $b) {
    return ($a.dmPelsWidth -eq $b.dmPelsWidth -and $a.dmPelsHeight -eq $b.dmPelsHeight -and
            $a.dmDisplayFrequency -eq $b.dmDisplayFrequency -and $a.dmBitsPerPel -eq $b.dmBitsPerPel -and
            $a.dmDisplayOrientation -eq $b.dmDisplayOrientation -and $a.dmDisplayFlags -eq $b.dmDisplayFlags -and
            $a.dmPositionX -eq $b.dmPositionX -and $a.dmPositionY -eq $b.dmPositionY)
}
function Screen-State {
    $area = [VolsiftDisplayMode+RECT]::new()
    if (-not [VolsiftDisplayMode]::SystemParametersInfoW(48, 0, [ref]$area, 0)) { throw "No native work area" }
    $dpi = [VolsiftDisplayMode]::GetDpiForSystem()
    if ($dpi -lt 48 -or $dpi -gt 384) { throw "Invalid system DPI" }
    return @{width=[VolsiftDisplayMode]::GetSystemMetrics(0);height=[VolsiftDisplayMode]::GetSystemMetrics(1);
             dpi=$dpi;visible_width=($area.Right-$area.Left)*96.0/$dpi;
             visible_height=($area.Bottom-$area.Top)*96.0/$dpi}
}
function Sufficient {
    $s = Screen-State
    return ($s.visible_width -ge 1360 -and $s.visible_height -ge 900)
}
function Save-Receipt {
    $record | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Receipt -Encoding utf8
}

$record = @{platform="Windows";status="failed";scope="temporary display mode of disposable hosted runner; no registry or permission changes";attempts=@()}
Save-Receipt
if ([VolsiftDisplayMode]::GetSystemMetrics(80) -ne 1) { throw "Expected exactly one native display" }
$record.before_geometry = Screen-State
$devices = @([VolsiftDisplayMode]::AttachedDevices())
$record.attached_devices = @($devices | ForEach-Object {
    @{name=$_.DeviceName;flags=$_.StateFlags}
})
Save-Receipt
if ($devices.Count -ne 1 -or ($devices[0].StateFlags -band 4) -eq 0 -or
    ($devices[0].StateFlags -band 8) -ne 0 -or [string]::IsNullOrEmpty($devices[0].DeviceName)) {
    throw "Expected one attached, non-mirroring primary display device"
}
$script:deviceName = $devices[0].DeviceName
$record.device_name = $script:deviceName
Save-Receipt
try {
    $original = Read-CurrentMode
} catch {
    $record.preparation_error = $_.Exception.Message
    Save-Receipt
    throw
}
$record.original_mode = Mode-Data $original
Save-Receipt
$ready = $false
$restored = $false
$childStatus = 2
try {
    $ready = Sufficient
    if (-not $ready) {
        $dpi = $record.before_geometry.dpi
        $modes = @()
        # Enumerate once from index zero, with a finite upper bound.
        for ($i=0; $i -lt 1024; $i++) {
            $m = [VolsiftDisplayMode]::NewMode()
            if (-not [VolsiftDisplayMode]::EnumDisplaySettings($script:deviceName, $i, [ref]$m)) { break }
            $modes += $m
        }
        $record.available_modes = @($modes | ForEach-Object { Mode-Data $_ })
        $candidates = @($modes | Where-Object {
            $_.dmPelsWidth * 96.0 / $dpi -ge 1400 -and $_.dmPelsHeight * 96.0 / $dpi -ge 950 -and
            $_.dmPelsWidth -le 3840 -and $_.dmPelsHeight -le 2160 -and
            $_.dmBitsPerPel -eq $original.dmBitsPerPel -and
            $_.dmDisplayOrientation -eq $original.dmDisplayOrientation -and
            -not (Same-Mode $_ $original)
        } | Sort-Object @{Expression={$_.dmPelsWidth * $_.dmPelsHeight}},
                        @{Expression={[Math]::Abs([double]$_.dmDisplayFrequency-$original.dmDisplayFrequency)}})
        foreach ($candidate in ($candidates | Select-Object -First 3)) {
            $mode = $candidate
            # CDS_TEST=2 tests the exact mode without changing it. Flags=0
            # changes only the current session, not the persisted registry.
            $test = [VolsiftDisplayMode]::ChangeMode($script:deviceName, [ref]$mode, 2)
            $result = $null
            if ($test -eq 0) {
                $result = [VolsiftDisplayMode]::ChangeMode($script:deviceName, [ref]$mode, 0)
                if ($result -eq 0) {
                    for ($n=0; $n -lt 20; $n++) {
                        if ((Same-Mode (Read-CurrentMode) $mode) -and (Sufficient)) { $ready=$true; break }
                        Start-Sleep -Milliseconds 200
                    }
                }
            }
            $record.attempts += @{requested_mode=(Mode-Data $candidate);test_result=$test;result=$result;actual_geometry=(Screen-State);ready=$ready}
            Save-Receipt
            if ($ready) { break }
        }
    }
    $record.ready = $ready
    $record.prepared_mode = Mode-Data (Read-CurrentMode)
    $record.prepared_geometry = Screen-State
    Save-Receipt
    # Preserve the smaller-size evidence even if the host lacks a suitable
    # mode; the same exact-size matrix still fails clamped sizes.
    $PSNativeCommandUseErrorActionPreference = $false
    & python $Driver --binary $Binary --helper $Helper --output $Output --window-matrix
    $childStatus = $LASTEXITCODE
    $record.matrix_exit_code = $childStatus
} finally {
    try {
        $restoreCode = 0
        if (-not (Same-Mode (Read-CurrentMode) $original)) {
            $restoreMode = $original
            $restoreCode = [VolsiftDisplayMode]::ChangeMode($script:deviceName, [ref]$restoreMode, 0)
        }
        $record.restore_result = $restoreCode
        if ($restoreCode -eq 0) {
            for ($n=0; $n -lt 20; $n++) {
                if (Same-Mode (Read-CurrentMode) $original) { $restored=$true; break }
                Start-Sleep -Milliseconds 200
            }
        }
        $record.restored_mode = Mode-Data (Read-CurrentMode)
        $record.restored_geometry = Screen-State
    } catch {
        $record.restore_error = $_.Exception.Message
        $restored = $false
    }
    $record.restored = $restored
    $record.status = if ($ready -and $restored -and $childStatus -eq 0) { "passed" } else { "failed" }
    Save-Receipt
}
$record | ConvertTo-Json -Depth 8 -Compress
if ($record.status -ne "passed") { throw "Native matrix or temporary display preparation/restoration failed" }
