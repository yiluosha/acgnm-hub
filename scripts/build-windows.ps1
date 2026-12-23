# Build ACGNM Hub on Windows: installer (NSIS .exe) + portable zip.
# Requirements: Rust (https://rustup.rs, MSVC toolchain + "Desktop development with C++" build tools).
# Usage (PowerShell, in the repo root):  .\scripts\build-windows.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Files from a downloaded zip carry a "from the internet" mark that makes PowerShell refuse to run them.
# Remove that mark from this repo's own scripts so later runs work without -ExecutionPolicy Bypass.
Get-ChildItem -Path $root -Recurse -File -Include *.ps1, *.cmd -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Rust is not installed. Get it from https://rustup.rs' }
if (@('mpv.exe', 'ffmpeg.exe', 'yt-dlp.exe') | Where-Object { -not (Test-Path "dist-bin\$_") }) { & "$PSScriptRoot\fetch-deps.ps1" }

function Invoke-Native([string]$what, [scriptblock]$cmd) {
  & $cmd
  if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)" }
}

# Note: never redirect a native command's stderr here; Windows PowerShell 5.1 turns that into an error.
$installed = cargo install --list
if (-not ($installed -match '^tauri-cli ')) {
  Write-Host 'Installing tauri-cli (one time, takes a few minutes)...'
  Invoke-Native 'cargo install tauri-cli' { cargo install tauri-cli --version '^2' --locked }
}

Write-Host 'Running core tests...'
Invoke-Native 'cargo test' { cargo test --locked -p acgnm-core -p acgnm-mpv -p acgnm-share -p acgnm-cli }

Write-Host 'Building...'
# The command line goes into dist-bin, so the installer and the portable copy both ship it as bin\acgnm-cli.exe.
Invoke-Native 'cargo build acgnm-cli' { cargo build --release --locked -p acgnm-cli }
Copy-Item 'target\release\acgnm-cli.exe' 'dist-bin\' -Force
Push-Location app\src-tauri
try { Invoke-Native 'cargo tauri build' { cargo tauri build } } finally { Pop-Location }

$release = Join-Path $root 'target\release'
$bundle = Join-Path $release 'bundle\nsis'
$installer = Get-ChildItem $bundle -Filter '*.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1

# Portable build. The zip is made from a fresh staging folder, so it never contains anyone's data.
# dist\ACGNM-Hub-portable is then UPDATED in place: program files are overwritten, and its data\
# folder (library, ratings, comments, covers, web logins) is never deleted or replaced.
$stage = Join-Path $root 'dist\.portable-staging'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path "$stage\bin", "$stage\plugins" | Out-Null
Copy-Item (Join-Path $release 'acgnm-hub.exe') "$stage\ACGNM Hub.exe"
Copy-Item 'dist-bin\*' "$stage\bin\" -Exclude 'README.txt'
Copy-Item -Recurse 'plugins\*' "$stage\plugins\"
Set-Content -Path "$stage\portable.txt" -Value 'This file turns on portable mode: library data is kept in the data\ folder next to the exe.'
$zip = Join-Path $root 'dist\ACGNM-Hub-portable.zip'
Remove-Item $zip -ErrorAction SilentlyContinue
Compress-Archive -Path "$stage\*" -DestinationPath $zip

$portable = Join-Path $root 'dist\ACGNM-Hub-portable'
New-Item -ItemType Directory -Force -Path $portable | Out-Null
# File by file (Copy-Item -Recurse into an existing folder can nest folders), so nothing else is touched.
Get-ChildItem $stage -Recurse -File | ForEach-Object {
  $rel = $_.FullName.Substring($stage.Length).TrimStart('\')
  $dest = Join-Path $portable $rel
  New-Item -ItemType Directory -Force -Path (Split-Path $dest) | Out-Null
  Copy-Item $_.FullName $dest -Force
}
Remove-Item -Recurse -Force $stage
if (Test-Path "$portable\data") { Write-Host "Kept existing library data in $portable\data" }
# The app used to be called ACGNM Player. Its library is only pointed at, never moved: it may be open.
$old = Join-Path $root 'dist\ACGNM-Player-portable\data'
if ((Test-Path $old) -and -not (Test-Path "$portable\data")) {
  Write-Host "Found the library of the old ACGNM Player: $old"
  Write-Host "To keep using it: close the old app, copy that data folder into $portable, then start ACGNM Hub."
}
if ($installer) { Copy-Item $installer.FullName (Join-Path $root 'dist\') }

Write-Host ''
Write-Host 'Done:'
Get-ChildItem (Join-Path $root 'dist') -File | Format-Table Name, @{n='MB';e={[math]::Round($_.Length/1MB,1)}}
