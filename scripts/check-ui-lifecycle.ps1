# Run on an interactive Windows desktop. Use a disposable copy so the test
# cannot activate the user's Core or mistake another Nivo window for its own.
[CmdletBinding()]
param(
    [string]$Executable = "$PSScriptRoot\..\Nivo.exe",
    [ValidateRange(1, 50)][int]$Cycles = 5,
    [switch]$Disconnect
)
$ErrorActionPreference = 'Stop'
if (-not ('NivoWindowProbe' -as [type])) {
    Add-Type @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public static class NivoWindowProbe {
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    public static string EventName(string dir, string kind) {
        ulong hash = 0xcbf29ce484222325;
        foreach (byte b in System.Text.Encoding.UTF8.GetBytes(dir)) {
            byte lower = (byte)(b >= 65 && b <= 90 ? b + 32 : b);
            hash = unchecked((hash ^ lower) * 0x100000001b3);
        }
        return "Local\\Nivo-" + hash.ToString("x16") + "-" + kind;
    }
    public static double ChangeVisibility(IntPtr hwnd, EventWaitHandle activate) {
        var sw = Stopwatch.StartNew();
        if (activate != null) activate.Set();
        else if (!PostMessage(hwnd, 0x10, IntPtr.Zero, IntPtr.Zero)) throw new Exception("WM_CLOSE failed");
        while (IsWindowVisible(hwnd) != (activate != null)) {
            if (sw.ElapsedMilliseconds > 3000) throw new TimeoutException("Window visibility did not change");
            if (sw.ElapsedMilliseconds < 50) Thread.Yield();
            else Thread.Sleep(1);
        }
        return Math.Round(sw.Elapsed.TotalMilliseconds, 2);
    }
    public static void MouseLeave(IntPtr hwnd) {
        if (!PostMessage(hwnd, 0x2A3, IntPtr.Zero, IntPtr.Zero)) throw new Exception("WM_MOUSELEAVE failed");
    }
}
'@
}
$tmp = [IO.Directory]::CreateTempSubdirectory('nivo-ui-').FullName
$name = "probe-" + [guid]::NewGuid().ToString('N')
$bin = Join-Path $tmp "$name.exe"
$core = $ui = $show = $settings = $null
try {
    Copy-Item -LiteralPath $Executable -Destination $bin
    $start = [Diagnostics.ProcessStartInfo]::new($bin, '--background')
    $start.UseShellExecute = $false
    $start.WindowStyle = 'Hidden'
    $start.WorkingDirectory = $tmp
    $start.Environment['LOCALAPPDATA'] = $tmp
    $start.Environment['CODEX_HOME'] = Join-Path $tmp 'codex'
    $core = [Diagnostics.Process]::Start($start)
    $dir = Join-Path $tmp 'Takt'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!$show -and $timer.ElapsedMilliseconds -lt 5000 -and !$core.HasExited) {
        Start-Sleep -Milliseconds 30
        [void][Threading.EventWaitHandle]::TryOpenExisting([NivoWindowProbe]::EventName($dir, 'Activate'), [ref]$show)
    }
    if (!$show) { throw 'Core did not start' }
    $settings = [Threading.EventWaitHandle]::OpenExisting([NivoWindowProbe]::EventName($dir, 'ActivateSettings'))
    [void]$show.Set()
    $timer.Restart()
    do {
        Start-Sleep -Milliseconds 20
        $ui = Get-Process -Name $name -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $bin -and $_.Id -ne $core.Id -and $_.MainWindowTitle -eq 'Nivo' } |
            Select-Object -First 1
        if ($timer.ElapsedMilliseconds -gt 10000) { throw 'No visible UI' }
    } until ($ui)
    $hwnd = $ui.MainWindowHandle
    [void]$ui.Handle # Retain a process handle to read the exit status.
    for ($i = 0; $i -le $Cycles; $i++) {
        Start-Sleep -Milliseconds 400
        [void][NivoWindowProbe]::ChangeVisibility($hwnd, $null)
        $timer.Restart()
        Start-Sleep -Milliseconds 200
        [NivoWindowProbe]::MouseLeave($hwnd)
        Start-Sleep -Milliseconds 200
        $before = $ui.TotalProcessorTime
        $sample = if ($i -eq $Cycles) { 3000 } else { 400 }
        Start-Sleep -Milliseconds $sample
        $ui.Refresh()
        $cpu = ($ui.TotalProcessorTime - $before).TotalMilliseconds
        Write-Output "Hidden CPU $cpu ms / $sample ms"
        if ($cpu -gt $sample * 0.1) { throw 'Hidden UI is busy' }
        if ($i -lt $Cycles) {
            $event = if ($i % 2) { $show } else { $settings }
            $ms = [NivoWindowProbe]::ChangeVisibility($hwnd, $event)
            Write-Output "Warm reopen $ms ms"
        }
    }
    if ($Disconnect) {
        $timer.Restart()
        $core.Kill()
    }
    if (!$ui.WaitForExit(13000) -or $ui.ExitCode -ne 0) { throw 'UI did not exit cleanly' }
    $elapsed = $timer.ElapsedMilliseconds
    Write-Output "UI exit $elapsed ms, code $($ui.ExitCode)"
    if ($Disconnect) {
        if ($elapsed -gt 3000) { throw 'Disconnect did not close the UI promptly' }
    } elseif ($elapsed -lt 11500 -or $elapsed -gt 14500 -or $core.HasExited) {
        throw 'Expected an independent UI unload after the 12 s grace period'
    }
} finally {
    foreach ($handle in @($show, $settings)) { if ($handle) { $handle.Dispose() } }
    if ($core -and !$core.HasExited) { $core.Kill(); $core.WaitForExit() }
    foreach ($child in (Get-Process -Name $name -ErrorAction SilentlyContinue)) {
        if ($child.Path -eq $bin -and !$child.WaitForExit(3000)) { $child.Kill(); $child.WaitForExit() }
    }
    if ((Resolve-Path -LiteralPath $tmp).Path -eq $tmp -and
        (Split-Path $tmp -Parent) -eq [IO.Path]::GetTempPath().TrimEnd('\') -and
        (Split-Path $tmp -Leaf) -like 'nivo-ui-*') {
        Remove-Item -LiteralPath $tmp -Recurse -Force
    }
}
