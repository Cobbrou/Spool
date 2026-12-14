# Downloads what the FFmpeg bindings need into .ffmpeg/ at the root of the
# repository, each archive pinned by URL and SHA-256 (ADR-0004, ADR-0015):
#   - Spool's FFmpeg build (tools/build-ffmpeg.sh, published by the
#     ffmpeg.yml workflow): DLLs, import libraries, headers, licenses;
#   - libclang.dll, used by bindgen to generate the bindings.
#
#   .\tools\fetch-ffmpeg.ps1
#   .\tools\fetch-ffmpeg.ps1 -Source dist   # also FFmpeg's source archive, into dist\
#
# .cargo/config.toml points rusty_ffmpeg and bindgen at .ffmpeg/. At run time
# the DLLs in .ffmpeg/bin must be on PATH:  $env:PATH = "$PWD\.ffmpeg\bin;$env:PATH"
#
# libclang is 18: rsmpeg 0.18 pins bindgen 0.71, which turns structs such as
# AVFormatContext into opaque types with libclang 22 and later.
param([string]$Source)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$build = 'https://github.com/Cobbrou/Spool/releases/download/ffmpeg-8.1.4-spool1/ffmpeg-8.1.4-spool1'
$ffmpeg = @{
    Url    = "$build-win64.zip"
    Sha256 = '7afa7888b39b49742c199d06dd870b29186f94ede15d1c41d5092eb9ba3ac62c'
}
$ffmpegSource = @{
    Url    = "$build-source.tar"
    Sha256 = 'b2775e1ff28119282839a49e7caf81377f5c9d894f33af85b152aef2b2c1374e'
}
# Official LLVM build repackaged on PyPI (https://pypi.org/project/libclang/18.1.1/).
$libclang = @{
    Url    = 'https://files.pythonhosted.org/packages/0b/2d/3f480b1e1d31eb3d6de5e3ef641954e5c67430d5ac93b7fa7e07589576c7/libclang-18.1.1-py2.py3-none-win_amd64.whl'
    Sha256 = '4dd2d3b82fab35e2bf9ca717d7b63ac990a3519c7e312f19fa8e86dcc712f7fb'
}

$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root '.ffmpeg'
$tmp = Join-Path ([IO.Path]::GetTempPath()) 'spool-fetch'

function Get-Verified($archive, $file) {
    try {
        Invoke-WebRequest $archive.Url -OutFile $file -UseBasicParsing
    } catch {
        # A private repository's releases need a sign-in, which gh has (GH_TOKEN in CI).
        if ($archive.Url -notmatch '^https://github\.com/([^/]+/[^/]+)/releases/download/([^/]+)/([^/]+)$') { throw }
        gh release download $Matches[2] --repo $Matches[1] --pattern $Matches[3] --output $file --clobber
        if ($LASTEXITCODE) { throw "Cannot download $($archive.Url): sign in to GitHub with 'gh auth login'." }
    }
    $actual = (Get-FileHash $file -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $archive.Sha256) { throw "$($archive.Url) checksum mismatch: expected $($archive.Sha256), got $actual" }
}

function Expand-Verified($archive, $name) {
    $file = Join-Path $tmp "$name.zip"
    Get-Verified $archive $file
    $dir = Join-Path $tmp $name
    Expand-Archive $file $dir
    $dir
}

if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
New-Item -ItemType Directory $tmp | Out-Null
$ffmpegDir = Expand-Verified $ffmpeg 'ffmpeg'
$libclangDir = Expand-Verified $libclang 'libclang'

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
Move-Item $ffmpegDir $dest
New-Item -ItemType Directory (Join-Path $dest 'libclang') | Out-Null
Move-Item (Join-Path $libclangDir 'libclang-18.1.1.data\platlib\clang\native\libclang.dll') (Join-Path $dest 'libclang')
Remove-Item -Recurse -Force $tmp
Write-Host "FFmpeg and libclang installed in $dest"

if ($Source) {
    New-Item -ItemType Directory -Force $Source | Out-Null
    $file = Join-Path $Source (Split-Path -Leaf $ffmpegSource.Url)
    Get-Verified $ffmpegSource $file
    Write-Host "FFmpeg's source archive saved as $file"
}
