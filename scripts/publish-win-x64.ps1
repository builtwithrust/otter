# Size-oriented Windows x64 publish for Otter (native UI, one portable exe).
# Usage: pwsh ./scripts/publish-win-x64.ps1

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$outDir = Join-Path $root "dist"

Write-Host "Building Otter native Win32 release..."
Push-Location $root
try {
    cargo build --release -p otter-app
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)" }
    $targetDir = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
} finally {
    Pop-Location
}

$releaseDir = Join-Path $targetDir "release"
$exe = Get-ChildItem -Path $releaseDir -Filter "otter.exe" -File -ErrorAction SilentlyContinue |
    Select-Object -First 1
if (-not $exe) {
    throw "otter.exe not found under $releaseDir"
}

New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$dest = Join-Path $outDir "otter.exe"
try {
    Copy-Item $exe.FullName $dest -Force -ErrorAction Stop
} catch {
    $dest = Join-Path $outDir "otter.next.exe"
    Copy-Item $exe.FullName $dest -Force
    Write-Warning "otter.exe is currently running; wrote updated binary to $dest"
}

Write-Host ("Published {0} ({1:N0} KB)" -f $dest, ($exe.Length / 1KB))
