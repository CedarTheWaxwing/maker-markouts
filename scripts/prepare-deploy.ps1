# Stage a clean SQLite snapshot and a production web build for Docker.
# Usage (from repo root):
#   .\scripts\prepare-deploy.ps1
# Optional:
#   .\scripts\prepare-deploy.ps1 -DbPath "D:\dev\flint-markouts\data\flint.db"

param(
    [string]$DbPath = "D:\dev\flint-markouts\data\flint.db"
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not (Test-Path $DbPath)) {
    throw "Database not found at $DbPath. Run a backfill first."
}

Write-Host "Checkpointing WAL at $DbPath"
python -c @"
import sqlite3, sys
path = sys.argv[1]
con = sqlite3.connect(path)
con.execute('PRAGMA wal_checkpoint(TRUNCATE)')
con.close()
print('checkpoint ok')
"@ $DbPath

$dataDir = Join-Path $Root "data"
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
$dest = Join-Path $dataDir "flint.db"
Write-Host "Copying snapshot to $dest"
Copy-Item -Force $DbPath $dest

# The API never reads raw_txs (it is only for replaying the decoder locally),
# and it is most of the file. Drop it from the deploy copy only.
Write-Host "Dropping raw transaction JSON from the snapshot"
python -c @"
import sqlite3, sys
con = sqlite3.connect(sys.argv[1])
con.execute('DELETE FROM raw_txs')
con.commit()
con.execute('VACUUM')
con.close()
print('snapshot trimmed')
"@ $dest

Write-Host "Building web/"
Push-Location (Join-Path $Root "web")
npm ci
npm run build
Pop-Location

$size = (Get-Item $dest).Length
Write-Host ("Ready. data/flint.db is {0:N1} MB. Next: docker build -t flint-markouts ." -f ($size / 1MB))
