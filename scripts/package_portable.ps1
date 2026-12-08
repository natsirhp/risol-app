# Builds a portable zip package of FlowDraft + RiSol with a run-anywhere launcher.
param(
    [string]$OutDir = "dist"
)

$ErrorActionPreference = "Stop"
$AppRoot = Split-Path -Parent $PSScriptRoot
$RepoRoot = Split-Path -Parent $AppRoot
$EngineRoot = Join-Path $RepoRoot "engine"

Write-Host "Building release binary..."
Push-Location $AppRoot
cargo build --release
Pop-Location

$Exe = Join-Path $AppRoot "target\release\flowdraft.exe"
if (-not (Test-Path $Exe)) {
    throw "Release binary not found at $Exe"
}

$Stage = Join-Path $AppRoot "$OutDir\RiSol-Portable"
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

Copy-Item $Exe (Join-Path $Stage "flowdraft.exe")
Copy-Item -Recurse -Force (Join-Path $AppRoot "stencils") (Join-Path $Stage "stencils")
Copy-Item -Recurse -Force (Join-Path $AppRoot "assets") (Join-Path $Stage "assets")

$EngineDest = Join-Path $Stage "engine"
New-Item -ItemType Directory -Force -Path $EngineDest | Out-Null
Copy-Item -Recurse -Force (Join-Path $EngineRoot "risol") (Join-Path $EngineDest "risol")
Copy-Item -Recurse -Force (Join-Path $EngineRoot "bin") (Join-Path $EngineDest "bin")
Copy-Item -Recurse -Force (Join-Path $EngineRoot "contract") (Join-Path $EngineDest "contract")
Get-ChildItem $EngineDest -Recurse -Include "__pycache__", ".pytest_cache" | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue

$Launcher = @"
@echo off
setlocal
set ROOT=%~dp0
set RISOL_LAUNCHER=%ROOT%engine\bin\risol.cmd
start "" "%ROOT%flowdraft.exe" --risol %*
"@
Set-Content -Path (Join-Path $Stage "RiSol-Portable.bat") -Value $Launcher -Encoding ASCII

$ZipPath = Join-Path $AppRoot "$OutDir\RiSol-Portable.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path $Stage -DestinationPath $ZipPath -CompressionLevel Optimal
Write-Host "Created portable package: $ZipPath"
