#!/usr/bin/env sh
# Run the demo locally: builds the API and page (only what changed), then serves
# from one process at http://127.0.0.1:8080 using the committed snapshot.
#
# Usage (from the repo root):
#   ./scripts/start.sh
# Environment overrides: PORT, DB_PATH, LIVE=1, REBUILD=1 (reinstall web packages), CARGO_TARGET_DIR.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PORT=${PORT:-8080}
DB_PATH=${DB_PATH:-"$ROOT/data/flint.db"}
TARGET=${CARGO_TARGET_DIR:-"$ROOT/indexer/target"}
EXE="$TARGET/release/flint-api"
[ -f "$EXE.exe" ] && EXE="$EXE.exe"
WEB="$ROOT/web/dist"

[ -f "$DB_PATH" ] || { echo "No database at $DB_PATH" >&2; exit 1; }

# Always build: cargo and vite only redo what changed, so after a pull this
# picks up new code, and when nothing changed it takes a second or two.
command -v cargo >/dev/null || { echo "Rust is not installed. Get it from https://rustup.rs" >&2; exit 1; }
command -v npm >/dev/null || { echo "Node.js is not installed. Get it from https://nodejs.org" >&2; exit 1; }

[ -f "$EXE" ] || echo "Building the API (the first build takes a few minutes)"
(cd "$ROOT/indexer" && cargo build --release --bin flint-api)
[ -f "$EXE" ] || EXE="$EXE.exe"

if [ "${REBUILD:-}" = "1" ] || [ ! -d "$ROOT/web/node_modules" ]; then
  (cd "$ROOT/web" && npm ci)
fi
(cd "$ROOT/web" && npm run build)

export HOST=127.0.0.1
export PORT
export DATABASE_URL="sqlite://$DB_PATH"
export WEB_DIST="$WEB"
[ "${LIVE:-}" = "1" ] && export LIVE=1 || unset LIVE

echo
echo "Open http://127.0.0.1:$PORT   (Ctrl+C to stop)"
exec "$EXE"
