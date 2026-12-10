# Builds the portable Windows app in dist\windows:
#   Crash Cart Console.exe                  (one file, nothing to install)
#   CrashCartConsole-windows-<arch>-<ver>.zip  (the same app with a short read-me)
# Run on Windows with Rust installed (https://rustup.rs, with the Visual Studio C++ build
# tools it asks for):  powershell -ExecutionPolicy Bypass -File packaging\windows\build-windows.ps1
# Add -Arch arm64 for Windows on Arm PCs (needs the Visual Studio "ARM64 build tools").
param([ValidateSet('x64', 'arm64')][string]$Arch = 'x64')
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$target = if ($Arch -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }

# 1. The program: one .exe with the C runtime, icon, version details and manifest built in.
rustup target add $target | Out-Null
cargo build --release --target $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 2. The app and its read-me, and a zip of both.
$out = "dist\windows\$Arch"
New-Item -ItemType Directory -Force -Path $out | Out-Null
$exe = Join-Path $out 'Crash Cart Console.exe'
$readme = Join-Path $out 'README.txt'
Copy-Item "target\$target\release\crash-cart-console.exe" $exe -Force
Copy-Item 'packaging\windows\README.txt' $readme -Force
$zip = Join-Path $out "CrashCartConsole-windows-$Arch-$version.zip"
Compress-Archive -Path $exe, $readme -DestinationPath $zip -Force

Write-Host "Done: $exe"
Write-Host "      $zip"
