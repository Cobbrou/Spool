@echo off
rem Cargo runner on Windows (.cargo/config.toml): runs a test or binary with
rem the FFmpeg DLLs fetched by tools/fetch-ffmpeg.ps1 on PATH.
set "PATH=%~dp0..\.ffmpeg\bin;%PATH%"
%*
exit /b %errorlevel%
