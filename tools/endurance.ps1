# Endurance test of the phase 1 exit criteria: spoold runs for hours, saves a
# clip at random intervals, and must neither leak nor write a broken clip.
#
#   spoold                         # installed, or target\release\spoold.exe
#   .\tools\endurance.ps1 [-Hours 8] [-ClipMinutes 10] [-SampleSeconds 60]
#
# Start spoold and a game (or anything moving on the captured monitor) first.
# The script keeps the machine and the display awake while it runs. It writes
# memory.csv (spoold's memory, handles and threads over time) and clips.csv to
# -Out, then checks every clip: still there, and Windows reads a duration from
# it. It exits with 1 if spoold died, a save failed or a clip is unreadable;
# judge the leak from memory.csv once the replay buffer has filled.
param(
    [double] $Hours = 8,
    [int] $ClipMinutes = 10,
    [int] $SampleSeconds = 60,
    [string] $Spool = 'spool',
    [string] $Out = (Join-Path $env:TEMP "spool-endurance-$(Get-Date -Format yyyyMMdd-HHmmss)")
)
$ErrorActionPreference = 'Stop'

$daemon = Get-Process spoold -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $daemon) { throw 'spoold is not running: start it first' }
New-Item -ItemType Directory -Force $Out | Out-Null

# Keep the machine and the display awake for this thread's lifetime
# (ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED).
Add-Type -Name Power -Namespace Spool -MemberDefinition '[DllImport("kernel32.dll")] public static extern int SetThreadExecutionState(int flags);'
[void][Spool.Power]::SetThreadExecutionState(0x80000003)

$memoryCsv = Join-Path $Out 'memory.csv'
$clipsCsv = Join-Path $Out 'clips.csv'
$failed = $false
$start = Get-Date
$end = $start.AddHours($Hours)
$nextClip = $start.AddMinutes((Get-Random -Minimum 1 -Maximum (2 * $ClipMinutes)))
& $Spool status
Write-Host "Running until $end, results in $Out"

while ((Get-Date) -lt $end) {
    $daemon.Refresh()
    if ($daemon.HasExited) { Write-Warning "spoold exited at $(Get-Date)"; $failed = $true; break }
    [pscustomobject]@{
        Time      = Get-Date -Format s
        PrivateMB = [math]::Round($daemon.PrivateMemorySize64 / 1MB, 1)
        WorkingMB = [math]::Round($daemon.WorkingSet64 / 1MB, 1)
        Handles   = $daemon.HandleCount
        Threads   = $daemon.Threads.Count
    } | Export-Csv $memoryCsv -Append -NoTypeInformation

    if ((Get-Date) -ge $nextClip) {
        $answer = (& $Spool clip 2>&1) -join ' '
        $path = if ($answer -match '^Clip saved: (.+) \([\d.]+ s\)$') { $Matches[1] } else { '' }
        if (-not $path) { Write-Warning "save failed: $answer"; $failed = $true }
        [pscustomobject]@{ Time = Get-Date -Format s; Path = $path; Answer = $answer } |
            Export-Csv $clipsCsv -Append -NoTypeInformation
        # Random gaps (average -ClipMinutes) so saves land at every point of the buffer.
        $nextClip = (Get-Date).AddMinutes((Get-Random -Minimum 1 -Maximum (2 * $ClipMinutes)))
    }
    Start-Sleep $SampleSeconds
}
[void][Spool.Power]::SetThreadExecutionState(0x80000000)
if (-not $daemon.HasExited) { & $Spool status }

# True if the file's top-level MP4 boxes add up to exactly its size: a cut or
# padded file fails, which the duration alone (index at the front) misses.
function Test-Boxes([string] $path) {
    $file = [IO.File]::OpenRead($path)
    try {
        $header = New-Object byte[] 16
        $at = 0L
        while ($at -lt $file.Length) {
            $file.Position = $at
            if ($file.Read($header, 0, 16) -lt 8) { return $false }
            $size = 0L
            foreach ($b in $header[0..3]) { $size = $size * 256 + $b }
            if ($size -eq 1) { $size = 0L; foreach ($b in $header[8..15]) { $size = $size * 256 + $b } }
            elseif ($size -eq 0) { $size = $file.Length - $at }  # box runs to the end
            if ($size -lt 8) { return $false }
            $at += $size
        }
        $at -eq $file.Length
    } finally { $file.Dispose() }
}

# A clip Windows cannot parse has no duration (System.Media.Duration, in 100 ns).
$shell = New-Object -ComObject Shell.Application
$clips = if (Test-Path $clipsCsv) { @(Import-Csv $clipsCsv | Where-Object Path) } else { @() }
$bad = foreach ($clip in $clips) {
    $item = if (Test-Path -LiteralPath $clip.Path) {
        $shell.Namespace((Split-Path $clip.Path)).ParseName((Split-Path $clip.Path -Leaf))
    }
    $duration = if ($item) { $item.ExtendedProperty('System.Media.Duration') }
    if (-not $duration -or -not (Test-Boxes $clip.Path)) { $clip.Path }
}
$memory = @(Import-Csv $memoryCsv)
Write-Host "Clips: $($clips.Count) saved, $(@($bad).Count) unreadable"
$bad | ForEach-Object { Write-Warning "unreadable clip: $_" }
# Memory after the first tenth of the run (buffer full) against the end.
$settled = $memory[[math]::Floor($memory.Count / 10)]
Write-Host "Private memory: $($settled.PrivateMB) MB at $($settled.Time), $($memory[-1].PrivateMB) MB at $($memory[-1].Time)"
Write-Host "Handles: $($settled.Handles) -> $($memory[-1].Handles); threads: $($settled.Threads) -> $($memory[-1].Threads)"
if ($failed -or $bad) { exit 1 }
