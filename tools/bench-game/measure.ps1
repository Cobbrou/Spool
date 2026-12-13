# Measures what the replay pipeline costs a game, with the stand-in game
# (bench-game) timing its own frames: no game, no PresentMon, no administrator
# rights. The game covers the main monitor while it runs: leave the machine
# alone meanwhile.
#
#   cargo build --release -p bench-game -p spool-pipeline --example capture
#   .\tools\bench-game\measure.ps1 -Configs '--adapter 1', '--adapter 1 --interval-ms 13'
#
# Each of the -Runs rounds runs the game alone, then once while the pipeline
# (examples/capture.rs) captures its window with each of the -Configs (extra
# arguments of the capture example). -Game passes arguments to the game.
param(
    [string[]] $Configs = @('--adapter 1'),
    [string] $Game = '',
    [int] $Runs = 3,
    [int] $Seconds = 20
)
$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot '..\..'
$gameExe = Join-Path $root 'target\release\bench-game.exe'
$capture = Join-Path $root 'target\release\examples\capture.exe'
$env:PATH = "$(Join-Path $root '.ffmpeg\bin');$env:PATH"
$warmup = 3

function Invoke-Game {
    $arguments = "--seconds $Seconds --warmup $warmup $Game"
    $out = & $gameExe ($arguments -split ' ' | Where-Object { $_ })
    if ($LASTEXITCODE -ne 0) { throw "bench-game failed: $out" }
    $out
}

function ConvertFrom-Line($line) {
    $values = @{}
    foreach ($m in [regex]::Matches($line, '(\w+)=("[^"]*"|\S+)')) { $values[$m.Groups[1].Value] = $m.Groups[2].Value.Trim('"') }
    $values
}

$rows = foreach ($i in 1..$Runs) {
    foreach ($c in -1..($Configs.Count - 1)) {
        $pipeline = $null
        if ($c -ge 0) {
            # The pipeline looks for the window once a second: start it first,
            # it captures from the game's warm-up on.
            $arguments = @('--window', 'bench-game.exe', '--seconds', ($Seconds + $warmup), '--settle', ($warmup + 1)) + ($Configs[$c] -split ' ')
            $log = Join-Path $env:TEMP "spool-bench-capture-$c-$i.txt"
            $pipeline = Start-Process $capture -NoNewWindow -PassThru -ArgumentList $arguments -RedirectStandardOutput $log
            $null = $pipeline.Handle  # or ExitCode stays empty
            Start-Sleep 1
        }
        $g = ConvertFrom-Line (Invoke-Game)
        $p = @{}
        if ($pipeline) {
            $pipeline.WaitForExit()
            if ($pipeline.ExitCode -ne 0) { throw "capture failed (config $c), see $log" }
            $p = ConvertFrom-Line (Get-Content $log -Raw)
        }
        [pscustomobject]@{
            Run        = $i
            Config     = if ($c -lt 0) { 'game alone' } else { "c$c" }
            Fps        = [double]$g.fps
            Low1Fps    = [double]$g.low1
            CpuMs      = [double]$g.cpu_ms
            PresentMs  = [double]$g.present_ms
            Encoded    = $p.encoded
            Duplicated = $p.duplicated
            Skipped    = $p.skipped
        }
    }
}
for ($c = 0; $c -lt $Configs.Count; $c++) { Write-Host "c$c = $($Configs[$c])" }
$rows | Format-Table -AutoSize
# Average per configuration, and its FPS change against the game alone.
$base = ($rows | Where-Object Config -eq 'game alone' | Measure-Object Fps -Average).Average
$rows | Group-Object Config | ForEach-Object {
    $fps = ($_.Group | Measure-Object Fps -Average).Average
    [pscustomobject]@{
        Config  = $_.Name
        Fps     = [math]::Round($fps, 1)
        Change  = '{0:+0.0;-0.0} %' -f (100 * ($fps / $base - 1))
        Low1Fps = [math]::Round(($_.Group | Measure-Object Low1Fps -Average).Average, 1)
        CpuMs   = [math]::Round(($_.Group | Measure-Object CpuMs -Average).Average, 3)
    }
} | Format-Table -AutoSize
