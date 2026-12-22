# Downloads the playback engine (mpv) and yt-dlp into dist-bin\, which the installer ships as bin\.
# Usage (PowerShell, in the repo root):  .\scripts\fetch-deps.ps1
# Re-run any time to update both.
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

function Get-LatestAsset($repo, $pattern) {
  $rel = Invoke-RestMethod -UseBasicParsing -Headers $headers -Uri "https://api.github.com/repos/$repo/releases/latest"
  $asset = $rel.assets | Where-Object { $_.name -match $pattern } | Select-Object -First 1
  if (-not $asset) { throw "No asset matching $pattern in $repo latest release" }
  return $asset
}

# ── mpv (x86_64, works on any 64-bit CPU; the -v3 builds need AVX2) ──
Write-Host 'Fetching mpv...'
$asset = $null
foreach ($repo in @('shinchiro/mpv-winbuild-cmake', 'zhongfly/mpv-winbuild')) {
  try { $asset = Get-LatestAsset $repo '^mpv-x86_64-\d{8}-git-[0-9a-f]+\.7z$'; break } catch { Write-Warning $_ }
}
if (-not $asset) { throw 'Could not find an mpv build to download.' }
$archive = Join-Path $tmp $asset.name
Invoke-WebRequest -UseBasicParsing -Headers $headers -Uri $asset.browser_download_url -OutFile $archive
$mpvDir = Join-Path $tmp 'mpv'
New-Item -ItemType Directory -Force -Path $mpvDir | Out-Null
$sevenZip = $null
$cmd7z = Get-Command 7z -ErrorAction SilentlyContinue
if ($cmd7z) { $sevenZip = $cmd7z.Source }
if (-not $sevenZip -and (Test-Path "$env:ProgramFiles\7-Zip\7z.exe")) { $sevenZip = "$env:ProgramFiles\7-Zip\7z.exe" }
if (-not $sevenZip) {
  # No 7-Zip installed: use the official standalone extractor (7zr.exe) from 7-zip.org for this run only.
  $sevenZip = Join-Path $tmp '7zr.exe'
  Invoke-WebRequest -UseBasicParsing -Uri 'https://www.7-zip.org/a/7zr.exe' -OutFile $sevenZip
}
& $sevenZip x $archive "-o$mpvDir" -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw "Extracting $($asset.name) failed" }
$mpvExe = Get-ChildItem -Path $mpvDir -Recurse -Filter 'mpv.exe' | Select-Object -First 1
if (-not $mpvExe) { throw 'mpv.exe not found in the archive.' }
Copy-Item $mpvExe.FullName $out -Force
Get-ChildItem -Path $mpvExe.DirectoryName -Filter '*.dll' | Copy-Item -Destination $out -Force
Write-Host "  mpv: $($asset.name)"

# ── yt-dlp ──
Write-Host 'Fetching yt-dlp...'
Invoke-WebRequest -UseBasicParsing -Headers $headers -Uri 'https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe' -OutFile (Join-Path $out 'yt-dlp.exe')

Remove-Item -Recurse -Force $tmp
Write-Host "Done. Files in $($out):"
Get-ChildItem $out | Format-Table Name, Length
