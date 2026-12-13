# Generates 30 s 1440p60 test clips in clips/: H.264, HEVC and AV1, encoded
# with NVENC like the pipeline would (2 s GOP, no B-frames). The noise keeps
# the bitrate near a game clip's; testsrc2 alone compresses to almost nothing.
#
#   .\tools\spike-tauri\gen-clips.ps1 [-Ffmpeg .ffmpeg\bin\ffmpeg.exe]
param(
    [string]$Ffmpeg = (Join-Path $PSScriptRoot '..\..\.ffmpeg\bin\ffmpeg.exe'),
    [int]$Seconds = 30
)
$ErrorActionPreference = 'Stop'
$out = Join-Path $PSScriptRoot 'clips'
New-Item -ItemType Directory -Force $out | Out-Null
$source = "testsrc2=size=2560x1440:rate=60,noise=alls=12:allf=t,format=yuv420p"
foreach ($c in @(
        @{ Name = 'h264'; Encoder = 'h264_nvenc'; Bitrate = '40M'; Tag = @() },
        @{ Name = 'hevc'; Encoder = 'hevc_nvenc'; Bitrate = '30M'; Tag = @('-tag:v', 'hvc1') },
        @{ Name = 'av1'; Encoder = 'av1_nvenc'; Bitrate = '25M'; Tag = @() })) {
    $file = Join-Path $out "1440p60-$($c.Name).mp4"
    & $Ffmpeg -hide_banner -loglevel error -y -f lavfi -i $source -t $Seconds `
        -c:v $c.Encoder -b:v $c.Bitrate -maxrate $c.Bitrate -g 120 -bf 0 @($c.Tag) `
        -movflags +faststart $file
    if ($LASTEXITCODE -ne 0) { throw "ffmpeg failed for $($c.Encoder)" }
    Write-Host "$file  $([math]::Round((Get-Item $file).Length / 1MB, 1)) MB"
}
