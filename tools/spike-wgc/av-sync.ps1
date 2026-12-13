# A/V sync test pattern for spike 4: a window titled "spool-av-sync" turns
# white and plays a 50 ms 1 kHz beep once per second, black otherwise.
# Capture it with: spike-wgc --window spool-av-sync ... --system-audio
# then measure the clip with av-sync-measure.ps1.
#
# The pattern has its own latency between the flash and the beep (DWM
# composition vs audio engine): the offset measured on a clip includes it.
param([int]$Seconds = 60)

Add-Type -AssemblyName System.Windows.Forms, System.Drawing

# 50 ms of 1 kHz sine, 48 kHz 16-bit mono, as an in-memory WAV.
$rate = 48000; $n = $rate / 20
$wav = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter($wav)
$w.Write([Text.Encoding]::ASCII.GetBytes('RIFF')); $w.Write([int](36 + 2 * $n))
$w.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt ')); $w.Write([int]16)
$w.Write([int16]1); $w.Write([int16]1); $w.Write([int]$rate); $w.Write([int](2 * $rate))
$w.Write([int16]2); $w.Write([int16]16)
$w.Write([Text.Encoding]::ASCII.GetBytes('data')); $w.Write([int](2 * $n))
for ($i = 0; $i -lt $n; $i++) { $w.Write([int16](16000 * [Math]::Sin(2 * [Math]::PI * 1000 * $i / $rate))) }
$wav.Position = 0
$player = New-Object System.Media.SoundPlayer($wav)
$player.Load()

$form = New-Object System.Windows.Forms.Form
$form.Text = 'spool-av-sync'
$form.ClientSize = New-Object System.Drawing.Size(640, 360)
$form.BackColor = [System.Drawing.Color]::Black
$form.TopMost = $true

$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 500
$script:white = $false
$script:ticks = 0
$timer.Add_Tick({
    $script:white = -not $script:white
    if ($script:white) {
        $form.BackColor = [System.Drawing.Color]::White
        $form.Refresh()
        $player.Play()
    } else {
        $form.BackColor = [System.Drawing.Color]::Black
    }
    $script:ticks++
    if ($script:ticks -ge 2 * $Seconds) { $form.Close() }
})
$form.Add_Shown({ $timer.Start() })
[void]$form.ShowDialog()
