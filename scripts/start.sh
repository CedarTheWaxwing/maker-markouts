#!/usr/bin/env sh
# Run the demo locally: builds what's missing, then serves the page and API
# from one process at http://127.0.0.1:8080 using the committed snapshot.
#
# Usage (from the repo root):
#   ./scripts/start.sh
# Environment overrides: PORT, DB_PATH, LIVE=1, REBUILD=1, CARGO_TARGET_DIR.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PORT=${PORT:-8080}
DB_PATH=${DB_PATH:-"$ROOT/data/flint.db"}
TARGET=${CARGO_TARGET_DIR:-"$ROOT/indexer/target"}
EXE="$TARGET/release/flint-api"
[ -f "$EXE.exe" ] && EXE="$EXE.exe"
WEB="$ROOT/web/dist"

[ -f "$DB_PATH" ] || { echo "No database at $DB_PATH" >&2; exit 1; }

if [ "${REBUILD:-}" = "1" ] || [ ! -f "$EXE" ]; then
  command -v cargo >/dev/null || { echo "Rust is not installed. Get it from https://rustup.rs" >&2; exit 1; }
  echo "Building the API (first build takes a few minutes)"
  (cd "$ROOT/indexer" && cargo build --release --bin flint-api)
  [ -f "$EXE" ] || EXE="$EXE.exe"
fi

if [ "${REBUILD:-}" = "1" ] || [ ! -f "$WEB/index.html" ]; then
  command -v npm >/dev/null || { echo "Node.js is not installed. Get it from https://nodejs.org" >&2; exit 1; }
  echo "Building the web page"
  (cd "$ROOT/web" && npm ci && npm run build)
fi

export HOST=127.0.0.1
export PORT
export DATABASE_URL="sqlite://$DB_PATH"
export WEB_DIST="$WEB"
[ "${LIVE:-}" = "1" ] && export LIVE=1 || unset LIVE

echo
echo "Open http://127.0.0.1:$PORT   (Ctrl+C to stop)"
exec "$EXE"
