# Measures a game's FPS with and without spike-wgc, using PresentMon.
#
# Run from an elevated PowerShell (PresentMon needs administrator rights or the
# "Performance Log Users" group), with the game running in a stable scene:
#
#   .\tools\spike-wgc\measure.ps1 -PresentMon C:\path\PresentMon.exe -Process TS4_x64 `
#       -Configs '--adapter 1 --encode h264_nvenc --min-interval-us 13000', '--adapter 1 --encode h264_nvenc --min-interval-us 13000 --eco'
#
# Each of the -Runs rounds records the game alone, then while spike-wgc captures
# its window with each of the -Configs (extra spike-wgc arguments; build with
# `--features encode` for --encode). CSV files, spike outputs and clips go to -Out.
param(
    [Parameter(Mandatory)] [string] $PresentMon,
    [Parameter(Mandatory)] [string] $Process,
    [string[]] $Configs = @('--adapter 0', '--adapter 1'),
    [int] $Runs = 3,
    [int] $Seconds = 20,
    [string] $Out = (Join-Path $PWD 'spike-wgc-runs')
)
$ErrorActionPreference = 'Stop'
$spike = Join-Path $PSScriptRoot '..\..\target\release\spike-wgc.exe'
$env:PATH = "$(Join-Path $PSScriptRoot '..\..\.ffmpeg\bin');$env:PATH"
New-Item -ItemType Directory -Force $Out | Out-Null
    $clock | Wait-Job | Remove-Job
$title = (Get-Process $Process).MainWindowTitle

function Invoke-PresentMon($name) {
    # Effective CPU clock (all cores), once per second: on a laptop the CPU, the
    # integrated GPU and the encoders share one power budget.
    $clock = Start-Job -ArgumentList $Seconds, (Join-Path $Out "$name.mhz") {
        param($seconds, $file)
        1..$seconds | ForEach-Object {
            $p = Get-CimInstance Win32_PerfFormattedData_Counters_ProcessorInformation -Filter "Name='_Total'"
            [int]($p.ProcessorFrequency * $p.PercentProcessorPerformance / 100)  # no decimal comma
            Start-Sleep 1
        } | Set-Content $file
    }
    & $PresentMon --process_name "$Process.exe" --timed $Seconds --terminate_after_timed `
        --stop_existing_session --no_console_stats --output_file (Join-Path $Out "$name.csv") | Out-Null
    $clock | Wait-Job | Remove-Job
}

foreach ($i in 1..$Runs) {
    Invoke-PresentMon "base_$i"
    foreach ($c in 0..($Configs.Count - 1)) {
        $name = "c$($c)_$i"
        $arguments = @('--seconds', ($Seconds + 4), '--window', "`"$title`"",
            '--output', (Join-Path $Out "$name.mp4")) + ($Configs[$c] -split ' ')
        $p = Start-Process $spike -NoNewWindow -PassThru -ArgumentList $arguments `
            -RedirectStandardOutput (Join-Path $Out "$name.txt") `
            -RedirectStandardError (Join-Path $Out "$name.err")
        Start-Sleep 2
        Invoke-PresentMon $name
        $p.WaitForExit()
    }
}

# Per run: average FPS, 1 % low (average FPS of the worst 1 % of frames), the
# game's CPU and GPU busy time per frame, and the average effective CPU clock.
for ($c = 0; $c -lt $Configs.Count; $c++) { Write-Host "c$c = $($Configs[$c])" }
Get-ChildItem $Out -Filter *.csv | Sort-Object Name | ForEach-Object {
    $rows = Import-Csv $_.FullName
    $ft = $rows | ForEach-Object { [double]$_.MsBetweenPresents } | Sort-Object
    $worst = $ft[([int][math]::Floor($ft.Count * 0.99))..($ft.Count - 1)]
    $mhz = $_.FullName -replace '\.csv$', '.mhz'
    [pscustomobject]@{
        Run       = $_.BaseName
        AvgFps    = [math]::Round(1000 / ($ft | Measure-Object -Average).Average, 1)
        Low1Fps   = [math]::Round(1000 / ($worst | Measure-Object -Average).Average, 1)
        CpuBusyMs = [math]::Round(($rows | ForEach-Object { [double]$_.MsCPUBusy } | Measure-Object -Average).Average, 2)
        GpuBusyMs = [math]::Round(($rows | ForEach-Object { [double]$_.MsGPUBusy } | Measure-Object -Average).Average, 2)
        CpuMHz    = if (Test-Path $mhz) { [math]::Round((Get-Content $mhz | Measure-Object -Average).Average) }
    }
} | Format-Table -AutoSize
