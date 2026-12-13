# Measures the A/V offset of a clip of the av-sync.ps1 pattern: for every
# black -> white flash of the video, the start of the next beep on each
# audio track. Needs ffprobe on PATH (.ffmpeg\bin).
# Usage: .\av-sync-measure.ps1 clip.mp4
param([Parameter(Mandatory)][string]$Clip)

$dir = Split-Path -Parent (Resolve-Path $Clip)
$name = Split-Path -Leaf $Clip
Push-Location $dir  # lavfi's movie filter does not like drive letters
try {
    # Video: times where the mean luma crosses 180 upwards (white flash; the
    # synthetic test pattern averages ~126 between flashes).
    $flashes = @()
    $prev = 0
    ffprobe -v error -f lavfi -i "movie=$name,signalstats" `
        -show_entries frame=pts_time:frame_tags=lavfi.signalstats.YAVG -of csv=p=0 |
        ForEach-Object {
            $t, $y = ($_ -split ',')[0..1]
            if ([double]$y -ge 180 -and $prev -lt 180) { $flashes += [double]$t }
            $prev = [double]$y
        }

    $streams = @(ffprobe -v error -select_streams a -show_entries stream=index -of csv=p=0 $name)
    for ($a = 0; $a -lt $streams.Count; $a++) {
        # Audio: starts of 5 ms windows louder than -30 dBFS after silence.
        $beeps = @()
        $loud = $false
        ffprobe -v error -f lavfi -i "amovie=${name}:si=$($streams[$a]),asetnsamples=n=240:p=0,astats=metadata=1:reset=1" `
            -show_entries frame=pts_time:frame_tags=lavfi.astats.Overall.RMS_level -of csv=p=0 |
            ForEach-Object {
                $t, $rms = ($_ -split ',')[0..1]
                $now = $rms -ne '-inf' -and [double]$rms -gt -30
                if ($now -and -not $loud) { $beeps += [double]$t }
                $loud = $now
            }
        $offsets = foreach ($f in $flashes) {
            $b = $beeps | Where-Object { $_ -ge $f - 0.25 -and $_ -le $f + 0.25 } | Select-Object -First 1
            if ($null -ne $b) { ($b - $f) * 1000 }
        }
        $s = $offsets | Measure-Object -Average -Minimum -Maximum
        '{0} stream {1}: {2} flashes, {3} beeps, {4} paired; beep - flash: mean {5:F1} ms, min {6:F1}, max {7:F1}' -f `
            $name, $streams[$a], $flashes.Count, $beeps.Count, $s.Count, $s.Average, $s.Minimum, $s.Maximum
    }
} finally {
    Pop-Location
}
