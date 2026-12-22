# Downloads the playback engine (mpv), ffmpeg (joins the video and audio yt-dlp downloads) and yt-dlp into dist-bin\, which the installer ships as bin\.
# Usage (PowerShell, in the repo root):  .\scripts\fetch-deps.ps1
# Re-run any time to update them.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Windows PowerShell 5.1 may default to old TLS versions that GitHub rejects.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'dist-bin'
New-Item -ItemType Directory -Force -Path $out | Out-Null
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("acgnm-deps-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$headers = @{ 'User-Agent' = 'acgnm-hub-build' }
if ($env:GITHUB_TOKEN) { $headers['Authorization'] = "Bearer $env:GITHUB_TOKEN" }

function Get-LatestRelease($repo) {
  return Invoke-RestMethod -UseBasicParsing -Headers $headers -Uri "https://api.github.com/repos/$repo/releases/latest"
}

function Find-Asset($release, $pattern) {
  $asset = $release.assets | Where-Object { $_.name -match $pattern } | Select-Object -First 1
  if (-not $asset) { throw "No asset matching $pattern in $($release.html_url)" }
  return $asset
}

# Downloads a .7z release asset, extracts it and returns the folder that holds $exe.
function Expand-Asset($asset, $exe) {
  $archive = Join-Path $tmp $asset.name
  Invoke-WebRequest -UseBasicParsing -Headers $headers -Uri $asset.browser_download_url -OutFile $archive
  $dir = Join-Path $tmp ([IO.Path]::GetFileNameWithoutExtension($exe))
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  & $sevenZip x $archive "-o$dir" -y | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "Extracting $($asset.name) failed" }
  $found = Get-ChildItem -Path $dir -Recurse -Filter $exe | Select-Object -First 1
  if (-not $found) { throw "$exe not found in $($asset.name)." }
  return $found.DirectoryName
}

# ── mpv and ffmpeg, from one release (x86_64, works on any 64-bit CPU; the -v3 builds need AVX2) ──
Write-Host 'Fetching mpv and ffmpeg...'
$mpv = $null
$ffmpeg = $null
foreach ($repo in @('shinchiro/mpv-winbuild-cmake', 'zhongfly/mpv-winbuild')) {
  try {
    $release = Get-LatestRelease $repo
    $mpv = Find-Asset $release '^mpv-x86_64-\d{8}-git-[0-9a-f]+\.7z$'
    $ffmpeg = Find-Asset $release '^ffmpeg-x86_64-git-[0-9a-f]+\.7z$'
    break
  } catch { Write-Warning $_ }
}
if (-not $mpv -or -not $ffmpeg) { throw 'Could not find an mpv and ffmpeg build to download.' }
$sevenZip = $null
$cmd7z = Get-Command 7z -ErrorAction SilentlyContinue
if ($cmd7z) { $sevenZip = $cmd7z.Source }
if (-not $sevenZip -and (Test-Path "$env:ProgramFiles\7-Zip\7z.exe")) { $sevenZip = "$env:ProgramFiles\7-Zip\7z.exe" }
if (-not $sevenZip) {
  # No 7-Zip installed: use the official standalone extractor (7zr.exe) from 7-zip.org for this run only.
  $sevenZip = Join-Path $tmp '7zr.exe'
  Invoke-WebRequest -UseBasicParsing -Uri 'https://www.7-zip.org/a/7zr.exe' -OutFile $sevenZip
}
$mpvDir = Expand-Asset $mpv 'mpv.exe'
Copy-Item (Join-Path $mpvDir 'mpv.exe') $out -Force
Get-ChildItem -Path $mpvDir -Filter '*.dll' | Copy-Item -Destination $out -Force
Write-Host "  mpv: $($mpv.name)"
$ffmpegDir = Expand-Asset $ffmpeg 'ffmpeg.exe'
Copy-Item (Join-Path $ffmpegDir 'ffmpeg.exe') $out -Force
Write-Host "  ffmpeg: $($ffmpeg.name)"

# ── yt-dlp ──
Write-Host 'Fetching yt-dlp...'
Invoke-WebRequest -UseBasicParsing -Headers $headers -Uri 'https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe' -OutFile (Join-Path $out 'yt-dlp.exe')

Remove-Item -Recurse -Force $tmp
Write-Host "Done. Files in $($out):"
Get-ChildItem $out | Format-Table Name, Length
