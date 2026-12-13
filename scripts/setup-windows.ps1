# One-time setup of a clone on Windows 11. Run it in PowerShell from anywhere:
#   powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1
# Needs already: Git, Rust (MSVC toolchain), the Visual Studio C++ build tools and LLVM.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

git config core.hooksPath .husky

sh scripts/fetch-ffmpeg.sh
if ($LASTEXITCODE) { throw 'fetch-ffmpeg.sh failed' }
sh scripts/fetch-fonts.sh
if ($LASTEXITCODE) { throw 'fetch-fonts.sh failed' }

# So that `cargo run` and `cargo test` find the FFmpeg DLLs, and the tests the ffmpeg command.
$path = [Environment]::GetEnvironmentVariable('Path', 'User')
$missing = 'ffmpeg-win\cli', 'ffmpeg-win\bin' | ForEach-Object { Join-Path $PWD $_ } |
    Where-Object { ($path -split ';') -notcontains $_ }
if ($missing) {
    [Environment]::SetEnvironmentVariable('Path', (@($missing) + $path) -join ';', 'User')
    Write-Host "Added $($missing -join ', ') to your PATH. Open a new terminal."
}
