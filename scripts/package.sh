#!/usr/bin/env bash
# Production bundles, then a linux-x64 .vsix that carries the bookworm-built server and the
# SingleStore driver. Run scripts/build-server.sh and scripts/build-driver.sh first.
# Output: extension/dbt-s2-linux-x64-<version>.vsix
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT="$REPO/extension"
BIN="$EXT/server/bin/dbt-s2"
cd "$EXT"

[ -x "$BIN" ] || { echo "The server binary is missing: $BIN. Run scripts/build-server.sh first." >&2; exit 1; }
for file in libadbc_driver_singlestore.so LICENSES.txt; do
  [ -s "$EXT/server/lib/dbt/$file" ] || { echo "Missing: $EXT/server/lib/dbt/$file. Run scripts/build-driver.sh first." >&2; exit 1; }
done
[ -d node_modules ] || npm ci --no-audit --no-fund

VERSION="$(node -p 'require("./package.json").version')"
VSIX="$EXT/dbt-s2-linux-x64-$VERSION.vsix"
rm -rf out "$VSIX"
# The repository README is the extension's page, without its tour: the screenshots stay out of
# the package, and vsce refuses a relative image when no repository is known.
awk '/^## /{ skip = ($0 == "## A tour") } !skip' "$REPO/README.md" > README.md
# vsce runs the vscode:prepublish script: the production bundles.
npx --no-install vsce package --target linux-x64 --no-dependencies --skip-license \
  --allow-missing-repository --out "$VSIX"

echo "==> contents"
LIST="$(unzip -Z1 "$VSIX")"
echo "$LIST"
fail() { echo "package check failed: $*" >&2; exit 1; }
grep -qx 'extension/server/bin/dbt-s2' <<<"$LIST" || fail "server binary not in the package"
unzip -Z "$VSIX" extension/server/bin/dbt-s2 | grep -q '^-rwx' || fail "server binary is not executable"
grep -qx 'extension/server/lib/dbt/libadbc_driver_singlestore.so' <<<"$LIST" || fail "SingleStore driver not in the package"
grep -qx 'extension/server/lib/dbt/LICENSES.txt' <<<"$LIST" || fail "the driver's licence texts are not in the package"
for file in language/jinja-sql.language-configuration.json syntaxes/jinja-sql.tmLanguage.json snippets/jinja-sql.json; do
  grep -qx "extension/$file" <<<"$LIST" || fail "$file not in the package"
done
! grep -Eq '\.(ts|tsx|map)$|node_modules/|(^|/)(src|dev|test)/' <<<"$LIST" || fail "sources, maps, dev harness or node_modules in the package"
echo "==> $VSIX ($(du -h "$VSIX" | cut -f1))"
