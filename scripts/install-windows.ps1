$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Resolve-Path (Join-Path $ScriptDir "..")
Set-Location $RepoRoot

Write-Host "[ag-sidekick] Building Pure-Rust release binaries..."
cargo build --release --workspace

$PluginBin = Join-Path $RepoRoot "plugin\bin"
$InstallBin = Join-Path $env:LOCALAPPDATA "ag-sidekick\bin"
New-Item -ItemType Directory -Force -Path $PluginBin | Out-Null
New-Item -ItemType Directory -Force -Path $InstallBin | Out-Null

foreach ($bin in @("ag-sidekick.exe", "ag-sidekick-hook.exe")) {
    $src = Join-Path $RepoRoot "target\release\$bin"
    Copy-Item -Force $src (Join-Path $PluginBin $bin)
    Copy-Item -Force $src (Join-Path $InstallBin $bin)
}

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not $userPath) { $userPath = "" }
$parts = $userPath -split ";" | Where-Object { $_.Trim() -ne "" }
if ($parts -notcontains $InstallBin) {
    $newPath = ($parts + $InstallBin) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
    $env:Path = "$env:Path;$InstallBin"
    Write-Host "[ag-sidekick] Added $InstallBin to User PATH."
}

& (Join-Path $InstallBin "ag-sidekick.exe") install-hooks --global
& (Join-Path $InstallBin "ag-sidekick.exe") status
