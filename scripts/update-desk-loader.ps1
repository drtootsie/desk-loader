# Windows one-command updater for Desk Loader (downloads latest GitHub Release installer)
$ErrorActionPreference = "Stop"

$repo = "drtootsie/desk-loader"
$api = "https://api.github.com/repos/$repo/releases/latest"

Write-Host "Checking latest Desk Loader release from $repo..." -ForegroundColor Cyan
$release = Invoke-RestMethod -Uri $api -Headers @{ "User-Agent" = "desk-loader-updater" }
$asset = $release.assets | Where-Object { $_.name -match '\.(msi|exe)$' } | Select-Object -First 1

if (-not $asset) {
    Write-Host "No Windows installer asset found in $($release.tag_name). Opening release page..." -ForegroundColor Yellow
    Start-Process $release.html_url
    exit 0
}

$dest = Join-Path $env:TEMP $asset.name
Write-Host "Downloading $($asset.name) ($($release.tag_name))..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $dest
Write-Host "Launching installer: $dest" -ForegroundColor Green
Start-Process $dest
