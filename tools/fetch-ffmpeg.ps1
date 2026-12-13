# Downloads what the FFmpeg bindings need into .ffmpeg/ at the root of the
# repository, each archive pinned by URL and SHA-256 (ADR-0004, ADR-0009):
#   - the FFmpeg build (GPL, shared): headers, import libraries, DLLs;
#   - libclang.dll, used by bindgen to generate the bindings.
#
#   .\tools\fetch-ffmpeg.ps1
#
# .cargo/config.toml points rusty_ffmpeg and bindgen at .ffmpeg/. At run time
# the DLLs in .ffmpeg/bin must be on PATH:  $env:PATH = "$PWD\.ffmpeg\bin;$env:PATH"
#
# libclang is 18: rsmpeg 0.18 pins bindgen 0.71, which turns structs such as
# AVFormatContext into opaque types with libclang 22 and later.
#
# ponytail: BtbN autobuilds are deleted after a while; mirror the archive in a
# Spool release (or build FFmpeg ourselves) before phase 1 ships.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$ffmpeg = @{
    Url    = 'https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-13-12-49/ffmpeg-n8.1.4-18-g22b33bc196-win64-gpl-shared-8.1.zip'
    Sha256 = '1bc54e4c08c8cab3e9ba4bc618d81007aef35c3d74880fb02b966c5a70abd3a3'
}
# Official LLVM build repackaged on PyPI (https://pypi.org/project/libclang/18.1.1/).
$libclang = @{
    Url    = 'https://files.pythonhosted.org/packages/0b/2d/3f480b1e1d31eb3d6de5e3ef641954e5c67430d5ac93b7fa7e07589576c7/libclang-18.1.1-py2.py3-none-win_amd64.whl'
    Sha256 = '4dd2d3b82fab35e2bf9ca717d7b63ac990a3519c7e312f19fa8e86dcc712f7fb'
}

$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root '.ffmpeg'
$tmp = Join-Path ([IO.Path]::GetTempPath()) 'spool-fetch'

function Get-Verified($archive, $name) {
    $file = Join-Path $tmp "$name.zip"
    Invoke-WebRequest $archive.Url -OutFile $file -UseBasicParsing
    $actual = (Get-FileHash $file -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $archive.Sha256) { throw "$name checksum mismatch: expected $($archive.Sha256), got $actual" }
    $dir = Join-Path $tmp $name
    Expand-Archive $file $dir
    $dir
}

if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
New-Item -ItemType Directory $tmp | Out-Null
$ffmpegDir = Get-Verified $ffmpeg 'ffmpeg'
$libclangDir = Get-Verified $libclang 'libclang'

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
Move-Item (Get-ChildItem $ffmpegDir -Directory | Select-Object -First 1).FullName $dest
New-Item -ItemType Directory (Join-Path $dest 'libclang') | Out-Null
Move-Item (Join-Path $libclangDir 'libclang-18.1.1.data\platlib\clang\native\libclang.dll') (Join-Path $dest 'libclang')
Remove-Item -Recurse -Force $tmp
Write-Host "FFmpeg and libclang installed in $dest"
