#!/usr/bin/env bash
# Production bundles, then a linux-x64 .vsix that carries the bookworm-built server.
# Run scripts/build-server.sh first. Output: extension/dbt-s2-linux-x64-<version>.vsix
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT="$REPO/extension"
BIN="$EXT/server/bin/dbt-s2"
cd "$EXT"

[ -x "$BIN" ] || { echo "The server binary is missing: $BIN. Run scripts/build-server.sh first." >&2; exit 1; }
[ -d node_modules ] || npm ci --no-audit --no-fund

VERSION="$(node -p 'require("./package.json").version')"
VSIX="$EXT/dbt-s2-linux-x64-$VERSION.vsix"
rm -rf out "$VSIX"
# The repository README is the extension's page; vsce reads it from the extension folder.
cp "$REPO/README.md" README.md
# vsce runs the vscode:prepublish script: the production bundles.
npx --no-install vsce package --target linux-x64 --no-dependencies --skip-license \
  --allow-missing-repository --out "$VSIX"

echo "==> contents"
LIST="$(unzip -Z1 "$VSIX")"
echo "$LIST"
fail() { echo "package check failed: $*" >&2; exit 1; }
grep -qx 'extension/server/bin/dbt-s2' <<<"$LIST" || fail "server binary not in the package"
unzip -Z "$VSIX" extension/server/bin/dbt-s2 | grep -q '^-rwx' || fail "server binary is not executable"
! grep -Eq '\.(ts|tsx|map)$|node_modules/|(^|/)(src|dev|test)/' <<<"$LIST" || fail "sources, maps, dev harness or node_modules in the package"
echo "==> $VSIX ($(du -h "$VSIX" | cut -f1))"
