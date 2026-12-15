# Packs the logo PNGs of assets/logo into assets/logo/spool.ico, the icon of
# spool-app.exe, spoold.exe, spool.exe, the tray and the installer. Run it
# again after changing the logo:
#
#   .\tools\make-icon.ps1
#
# The 256 px entry stays PNG-compressed; the smaller ones become 32-bit BMP,
# because the resource compiler rejects PNG below 256 px (RC2176 "old DIB").
# ICO sizes stop at 256 px.

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$logo = Join-Path $PSScriptRoot '..\assets\logo'
$sizes = 16, 32, 64, 128, 256

# A BITMAPINFOHEADER, the BGRA rows bottom-up, then the 1-bit transparency
# mask (rows padded to 4 bytes), which 32-bit icons still carry.
function ConvertTo-IconDib([string] $png) {
  $bitmap = [Drawing.Bitmap]::new($png)
  try {
    $side = $bitmap.Width
    $maskStride = [int]([math]::Ceiling($side / 32) * 4)
    $out = [IO.MemoryStream]::new()
    $writer = [IO.BinaryWriter]::new($out)
    $writer.Write([uint32]40); $writer.Write([int32]$side); $writer.Write([int32]($side * 2))
    $writer.Write([uint16]1); $writer.Write([uint16]32); $writer.Write([uint32]0)
    $writer.Write([uint32]($side * $side * 4 + $maskStride * $side))
    $writer.Write([int32]0); $writer.Write([int32]0); $writer.Write([uint32]0); $writer.Write([uint32]0)
    $mask = [byte[]]::new($maskStride * $side)
    for ($y = $side - 1; $y -ge 0; $y--) {
      $row = $side - 1 - $y
      for ($x = 0; $x -lt $side; $x++) {
        $c = $bitmap.GetPixel($x, $y)
        $writer.Write([byte]$c.B); $writer.Write([byte]$c.G); $writer.Write([byte]$c.R); $writer.Write([byte]$c.A)
        if ($c.A -eq 0) { $mask[$row * $maskStride + [math]::Floor($x / 8)] = $mask[$row * $maskStride + [math]::Floor($x / 8)] -bor (0x80 -shr ($x % 8)) }
      }
    }
    $writer.Write($mask)
    $writer.Flush()
    return , $out.ToArray()
  } finally {
    $bitmap.Dispose()
  }
}

$images = foreach ($size in $sizes) {
  $png = (Resolve-Path (Join-Path $logo "spool-ring-write-head-${size}px.png")).Path
  if ($size -ge 256) { , [IO.File]::ReadAllBytes($png) } else { , (ConvertTo-IconDib $png) }
}

$out = [IO.MemoryStream]::new()
$writer = [IO.BinaryWriter]::new($out)
# ICONDIR: reserved, type 1 (icon), count.
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
  # ICONDIRENTRY: width and height (0 means 256), colors, reserved, planes,
  # bits per pixel, size, offset.
  $side = [byte]($sizes[$i] % 256)
  $writer.Write($side); $writer.Write($side); $writer.Write([byte]0); $writer.Write([byte]0)
  $writer.Write([uint16]1); $writer.Write([uint16]32)
  $writer.Write([uint32]$images[$i].Length); $writer.Write([uint32]$offset)
  $offset += $images[$i].Length
}
foreach ($image in $images) { $writer.Write($image) }
$writer.Flush()
[IO.File]::WriteAllBytes((Join-Path $logo 'spool.ico'), $out.ToArray())
