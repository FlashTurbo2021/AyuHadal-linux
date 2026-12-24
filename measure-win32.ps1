# Windows x64. Measure one process in idle or animated mode after a two-second warmup.
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateRange(5, 60)][int]$Seconds = 8,
    [switch]$Animated
)
$ErrorActionPreference = 'Stop'
if ($Exe -notmatch '^[A-Za-z]:[\\/].+\.exe$' -or !(Test-Path -LiteralPath $Exe -PathType Leaf)) {
    throw 'Expected an absolute local path to the prototype .exe'
}

if (-not ('Win32BenchProbe' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Win32BenchProbe {
    delegate bool Callback(IntPtr window, IntPtr param);
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32")] static extern bool EnumWindows(Callback callback, IntPtr param);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr window, out Rect bounds);
    [DllImport("user32")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32")] public static extern uint GetGuiResources(IntPtr process, uint type);
    [DllImport("user32", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern IntPtr GetPropW(IntPtr window, string name);
    public static long Frames(IntPtr window) {
        return GetPropW(window, "HadalFrameCount").ToInt64();
    }
    [StructLayout(LayoutKind.Sequential)] struct CountersEx2 {
        public uint Size, Faults;
        public UIntPtr PeakWS, WS, PeakPaged, Paged, PeakNonPaged, NonPaged;
        public UIntPtr Pagefile, PeakPagefile, Private, PrivateWS;
        public ulong SharedCommit;
    }
    [DllImport("kernel32")] static extern bool K32GetProcessMemoryInfo(IntPtr process, out CountersEx2 info, uint size);
    public static ulong PrivateWorkingSet(IntPtr process) {
        CountersEx2 c;
        return K32GetProcessMemoryInfo(process, out c, (uint)Marshal.SizeOf(typeof(CountersEx2)))
            ? c.PrivateWS.ToUInt64() : 0;
    }
    static bool OwnedBy(IntPtr window, uint id) {
        uint owner;
        return GetWindowThreadProcessId(window, out owner) != 0 && owner == id;
    }
    public static IntPtr FindMainWindow(uint id) {
        IntPtr found = IntPtr.Zero;
        long best = 0;
        EnumWindows(delegate(IntPtr window, IntPtr ignored) {
            Rect rect;
            if (OwnedBy(window, id) && GetClientRect(window, out rect) && rect.Right >= 300) {
                long area = (long)rect.Right * rect.Bottom;
                if (area > best) { found = window; best = area; }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static bool Close(uint id, IntPtr window) {
        return OwnedBy(window, id) && PostMessageW(window, 0x0010, IntPtr.Zero, IntPtr.Zero);
    }
}
'@
}

$window = [IntPtr]::Zero
$metrics = $null
$argument = if ($Animated) { '--motion-bench' } else { '--bench' }
$app = Start-Process -FilePath $Exe -ArgumentList $argument -WorkingDirectory (Split-Path -LiteralPath $Exe) -WindowStyle Hidden -PassThru
try {
    $startup = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($app.HasExited) { throw "Prototype exited early, code $($app.ExitCode)" }
        $window = [Win32BenchProbe]::FindMainWindow($app.Id)
        if ($window -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 50
    } while ($startup.Elapsed.TotalSeconds -lt 12)
    if ($window -eq [IntPtr]::Zero) { throw "No main window for PID $($app.Id)" }
    Start-Sleep -Seconds 2
    $app.Refresh()
    $gdiBefore = [Win32BenchProbe]::GetGuiResources($app.Handle, 0)
    $cpuBefore = $app.TotalProcessorTime
    $framesBefore = [Win32BenchProbe]::Frames($window)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $Seconds
    $elapsedMs = $timer.Elapsed.TotalMilliseconds
    $framesAfter = [Win32BenchProbe]::Frames($window)
    $app.Refresh()
    if ($app.HasExited) { throw "Prototype exited during the test, code $($app.ExitCode)" }
    $cpuMs = ($app.TotalProcessorTime - $cpuBefore).TotalMilliseconds
    $privateWS = [Win32BenchProbe]::PrivateWorkingSet($app.Handle)
    # A missing window property reads as zero. Treat two zero samples as unavailable.
    $frames = if ($framesAfter -gt 0 -and $framesAfter -ge $framesBefore) { $framesAfter - $framesBefore }
    $metrics = [ordered]@{
        Mode = if ($Animated) { 'motion' } else { 'idle' }
        ExeKiB = [math]::Round((Get-Item -LiteralPath $Exe).Length / 1KB, 1)
        Visible = [Win32BenchProbe]::IsWindowVisible($window)
        SampleSeconds = [math]::Round($elapsedMs / 1000, 3)
        IdleSeconds = if (!$Animated) { [math]::Round($elapsedMs / 1000, 3) }
        Frames = $frames
        FramesPerSecond = if ($null -ne $frames) { [math]::Round(1000 * $frames / $elapsedMs, 2) }
        CpuMs = [math]::Round($cpuMs, 3)
        CpuOneCorePercent = [math]::Round(100 * $cpuMs / $elapsedMs, 4)
        PrivateCommitMiB = [math]::Round($app.PrivateMemorySize64 / 1MB, 3)
        PrivateWorkingSetMiB = if ($privateWS) { [math]::Round($privateWS / 1MB, 3) }
        WorkingSetMiB = [math]::Round($app.WorkingSet64 / 1MB, 3)
        PeakWorkingSetMiB = [math]::Round($app.PeakWorkingSet64 / 1MB, 3)
        GdiBefore = $gdiBefore
        GdiAfter = [Win32BenchProbe]::GetGuiResources($app.Handle, 0)
    }
} finally {
    if (!$app.HasExited) {
        if ($window -eq [IntPtr]::Zero) { $window = [Win32BenchProbe]::FindMainWindow($app.Id) }
        if (![Win32BenchProbe]::Close($app.Id, $window) -or !$app.WaitForExit(5000)) {
            Write-Warning "Could not close the prototype normally (PID $($app.Id)). No forced termination."
        }
    }
    if ($app.HasExited -and $null -ne $metrics) { $metrics['ExitCode'] = $app.ExitCode }
    $app.Dispose()
}
[pscustomobject]$metrics

