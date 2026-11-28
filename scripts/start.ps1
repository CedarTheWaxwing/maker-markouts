# Run the demo locally: builds the API and page (only what changed), then serves
# from one process at http://127.0.0.1:8080 using the committed snapshot.
#
# Usage (from the repo root):
#   .\scripts\start.ps1
# Options:
#   -Port 8080      port to listen on
#   -Live           follow Flint's live fill stream (writes new fills to the snapshot)
#   -Rebuild        reinstall the web packages before building
#   -DbPath path    use another SQLite file (for example your full working database)

param(
    [string]$Port = "8080",
    [string]$DbPath = "",
    [switch]$Live,
    [switch]$Rebuild
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot

if (-not $DbPath) { $DbPath = Join-Path $Root "data\flint.db" }
if (-not (Test-Path $DbPath)) { throw "No database at $DbPath." }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root "indexer\target" }
$exe = Join-Path $target "release\flint-api.exe"
$web = Join-Path $Root "web\dist"

# Always build: cargo and vite only redo what changed, so after a pull this
# picks up new code, and when nothing changed it takes a second or two.
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw "Rust is not installed. Get it from https://rustup.rs" }
if (-not (Get-Command npm -ErrorAction SilentlyContinue)) { throw "Node.js is not installed. Get it from https://nodejs.org" }

if (-not (Test-Path $exe)) { Write-Host "Building the API (the first build takes a few minutes)" }
Push-Location (Join-Path $Root "indexer")
cargo build --release --bin flint-api
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build failed" }
Pop-Location

Push-Location (Join-Path $Root "web")
if ($Rebuild -or -not (Test-Path "node_modules")) {
    npm ci
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "npm ci failed" }
}
npm run build
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "npm run build failed" }
Pop-Location

$env:HOST = "127.0.0.1"
$env:PORT = $Port
$env:DATABASE_URL = "sqlite://$((Resolve-Path $DbPath).Path -replace '\\','/')"
$env:WEB_DIST = $web
if ($Live) { $env:LIVE = "1" } else { Remove-Item Env:LIVE -ErrorAction SilentlyContinue }

Write-Host ""
Write-Host "Open http://127.0.0.1:$Port   (Ctrl+C to stop)"
& $exe
