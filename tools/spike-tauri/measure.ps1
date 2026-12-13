# Measures the spike: startup time and idle memory, then for each clip the
# playback report of the page with the memory and CPU of the whole process
# tree (spike-tauri.exe + its msedgewebview2.exe children).
#
#   .\tools\spike-tauri\measure.ps1 -Clips (Get-ChildItem tools\spike-tauri\clips\*.mp4) [-Seconds 20] [-Runs 3]
#
# Memory = private working set (Task Manager's "Memory" column), summed over
# the tree; sampled about once per second.
param(
    [string[]]$Clips = @(),
    [double]$Seconds = 20,
    [int]$Runs = 3,
    [string]$Exe = (Join-Path $PSScriptRoot 'src-tauri\target\release\spike-tauri.exe')
)
$ErrorActionPreference = 'Stop'
$cores = [Environment]::ProcessorCount

function Get-Tree([int]$root) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId
    $tree = @($root)
    do {
        $added = @($all | Where-Object { $tree -notcontains $_.ProcessId -and $tree -contains $_.ParentProcessId } |
                ForEach-Object { [int]$_.ProcessId })
        $tree += $added
    } while ($added.Count)
    $tree
}

function Get-Sample([int]$root) {
    $tree = Get-Tree $root
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Property IDProcess, WorkingSetPrivate |
        Where-Object { $tree -contains $_.IDProcess }
    $cpu = (Get-Process -Id $tree -ErrorAction SilentlyContinue | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } |
            Measure-Object -Sum).Sum
    [pscustomobject]@{
        Processes = $tree.Count
        PrivateMB = ($perf | Measure-Object -Property WorkingSetPrivate -Sum).Sum / 1MB
        CpuMs     = [double]$cpu
        At        = [Diagnostics.Stopwatch]::GetTimestamp()
    }
}

# Starts the spike, returns the process, the stdout file and the startup time.
function Start-Spike([string[]]$arguments) {
    $log = [IO.Path]::GetTempFileName()
    $t0 = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $extra = @{}
    if ($arguments) { $extra.ArgumentList = $arguments }
    $p = Start-Process $Exe @extra -PassThru -RedirectStandardOutput $log
    while (-not (Select-String -Path $log -Pattern '^ready (\d+)' -Quiet)) {
        if ($p.HasExited) { throw "spike-tauri exited before it was ready" }
        Start-Sleep -Milliseconds 20
    }
    $ready = [long](Select-String -Path $log -Pattern '^ready (\d+)').Matches[0].Groups[1].Value
    [pscustomobject]@{ Process = $p; Log = $log; StartupMs = $ready - $t0 }
}

function Stop-Spike($s) {
    if (-not $s.Process.HasExited) { Stop-Process -Id $s.Process.Id -Force }
    $s.Process.WaitForExit()
    Remove-Item $s.Log -ErrorAction SilentlyContinue
}

Write-Host "Startup and idle memory ($Runs runs; window painted, no clip):"
for ($i = 1; $i -le $Runs; $i++) {
    $s = Start-Spike @()
    Start-Sleep -Seconds 5
    $m = Get-Sample $s.Process.Id
    Write-Host ("  run {0}: startup {1} ms, {2} processes, {3:N1} MB private" -f $i, $s.StartupMs, $m.Processes, $m.PrivateMB)
    Stop-Spike $s
}

foreach ($clip in $Clips) {
    for ($i = 1; $i -le $Runs; $i++) {
        $s = Start-Spike @("`"$clip`"", '--seconds', $Seconds)
        $samples = @()
        while (-not $s.Process.HasExited) {
            $samples += Get-Sample $s.Process.Id
            Start-Sleep -Milliseconds 500
        }
        $report = (Select-String -Path $s.Log -Pattern '^report (.*)').Matches[0].Groups[1].Value | ConvertFrom-Json
        Stop-Spike $s
        # CPU over the playback window only: skip the first 2 samples (load) and the last 2 (seeks, exit).
        $play = $samples[2..($samples.Count - 3)]
        $first = $play[0]; $last = $play[-1]
        $wallMs = ($last.At - $first.At) * 1000 / [Diagnostics.Stopwatch]::Frequency
        $cpuPct = ($last.CpuMs - $first.CpuMs) / $wallMs / $cores * 100
        $mem = $samples | Measure-Object -Property PrivateMB -Average -Maximum
        Write-Host ("{0} run {1}: startup {2} ms, memory avg {3:N0} / peak {4:N0} MB, CPU {5:N1} % of the machine" -f `
                (Split-Path $clip -Leaf), $i, $s.StartupMs, $mem.Average, $mem.Maximum, $cpuPct)
        Write-Host "  $($report | ConvertTo-Json -Compress)"
    }
}
