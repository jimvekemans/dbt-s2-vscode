#!/usr/bin/env bash
# Production bundles, then a .vsix.
#   scripts/package.sh [--mode bundled]  carries the bookworm-built server and the SingleStore driver, for linux-x64
#                                        (run scripts/build-server.sh and scripts/build-driver.sh first)
#   scripts/package.sh --mode thin       carries neither: extension/binaries.json says what to download
#                                        (run scripts/release-assets.sh first); this is the Marketplace package.
#                                        It names no platform: a window on Windows or macOS that runs it on the
#                                        Linux side looks it up by its own platform, and finds none otherwise.
# Output: extension/dbt-s2-linux-x64-<version>.vsix, or the file named in PACKAGE_OUT
set -euo pipefail

usage() { echo "usage: $0 [--mode bundled|thin]" >&2; exit 2; }
MODE=bundled
if [ "${1:-}" = --mode ] && [ $# -eq 2 ]; then MODE="$2"; elif [ $# -ne 0 ]; then usage; fi
[ "$MODE" = bundled ] || [ "$MODE" = thin ] || usage

for tool in node npm npx unzip awk; do
  command -v "$tool" >/dev/null || { echo "$tool is needed and is not on PATH" >&2; exit 1; }
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT="$REPO/extension"
BIN="$EXT/server/bin/dbt-s2"
MAX_THIN_BYTES=$((5 * 1024 * 1024))
cd "$EXT"

fail() { echo "package check failed: $*" >&2; exit 1; }
[ -s "$REPO/README.md" ] || { echo "Missing: $REPO/README.md" >&2; exit 1; }
if [ "$MODE" = bundled ]; then
  [ -x "$BIN" ] || { echo "The server binary is missing: $BIN. Run scripts/build-server.sh first." >&2; exit 1; }
  for file in libadbc_driver_singlestore.so LICENSES.txt; do
    [ -s "$EXT/server/lib/dbt/$file" ] || { echo "Missing: $EXT/server/lib/dbt/$file. Run scripts/build-driver.sh first." >&2; exit 1; }
  done
else
  [ -s binaries.json ] || { echo "Missing: $EXT/binaries.json. Run scripts/release-assets.sh <version> first." >&2; exit 1; }
  for file in LICENSE.txt CHANGELOG.md THIRD-PARTY-NOTICES.txt; do
    [ -s "$REPO/$file" ] || { echo "Missing: $REPO/$file" >&2; exit 1; }
  done
fi
[ -d node_modules ] || npm ci --no-audit --no-fund

VERSION="$(node -p 'require("./package.json").version')"
VSIX="${PACKAGE_OUT:-$EXT/dbt-s2-linux-x64-$VERSION.vsix}"
if [ "$MODE" = thin ]; then
  listed="$(node -p 'require("./binaries.json").version')"
  [ "$listed" = "$VERSION" ] || { echo "binaries.json is for $listed, package.json says $VERSION" >&2; exit 1; }
  # What the Marketplace needs to know about the package; vsce only warns about some of it.
  node -e '
    const m = require("./package.json");
    const missing = [];
    if (m.publisher !== "jimvekemans") missing.push(`publisher "jimvekemans" (it is ${JSON.stringify(m.publisher)})`);
    if (!m.repository) missing.push("repository");
    if (!m.license || m.license === "UNLICENSED") missing.push("license");
    if (m.private) missing.push("no \"private\": true");
    if (missing.length) { console.error("package.json needs: " + missing.join(", ")); process.exit(1); }'
fi
rm -rf out "$VSIX"
# The repository README is the extension's page, without its tour: the screenshots stay out of
# the package, and vsce refuses a relative image when no repository is known.
awk '/^## /{ skip = ($0 == "## A tour") } !skip' "$REPO/README.md" > README.md
# vsce would resolve a relative link against the repository of package.json, which holds none of
# the files the repository README points at in the repository's own layout: use absolute links.
if relative="$(grep -n -P '\]\((?!https?://|#|mailto:)[^)\s]|(src|href)="(?!https?://|#|mailto:)' README.md)"; then
  fail "the packaged README has a relative link; use an absolute https://github.com/... one:
$relative"
fi

work="$(mktemp -d)"
copied=()
trap 'rm -rf "$work"; [ ${#copied[@]} -eq 0 ] || rm -f "${copied[@]}"' EXIT

if [ "$MODE" = bundled ]; then
  # Keep binaries.json out of bundled packages even if an earlier release-assets run left one in extension/.
  grep -v '^!binaries\.json$' .vscodeignore > "$work/vscodeignore"
  # vsce runs the vscode:prepublish script: the production bundles.
  npx --no-install vsce package --target linux-x64 --no-dependencies --skip-license \
    --allow-missing-repository --ignoreFile "$work/vscodeignore" --out "$VSIX"
else
  # The licence and the notices travel with the package; vsce reads the licence from LICENSE*.
  copied=(LICENSE.txt CHANGELOG.md THIRD-PARTY-NOTICES.txt)
  cp "${copied[@]/#/$REPO/}" .
  # .vscodeignore without what it lets in of server/, and with what the thin package carries.
  { grep -v '^!server/' .vscodeignore; printf '%s\n' '!LICENSE*' '!CHANGELOG.md' '!THIRD-PARTY-NOTICES.txt' '!binaries.json'; } > "$work/vscodeignore"
  npx --no-install vsce package --no-dependencies --ignoreFile "$work/vscodeignore" --out "$VSIX"
fi

echo "==> contents"
LIST="$(unzip -Z1 "$VSIX")"
echo "$LIST"
platform="$(unzip -p "$VSIX" extension.vsixmanifest | sed -n 's/.*<Identity [^>]*TargetPlatform="\([^"]*\)".*/\1/p')"
if [ "$MODE" = bundled ]; then
  [ "$platform" = linux-x64 ] || fail "the bundled package is for \"$platform\", not linux-x64"
else
  [ -z "$platform" ] || fail "the thin package names the platform $platform; it must name none"
fi
if [ "$MODE" = bundled ]; then
  grep -qx 'extension/server/bin/dbt-s2' <<<"$LIST" || fail "server binary not in the package"
  unzip -Z "$VSIX" extension/server/bin/dbt-s2 | grep -q '^-rwx' || fail "server binary is not executable"
  grep -qx 'extension/server/lib/dbt/libadbc_driver_singlestore.so' <<<"$LIST" || fail "SingleStore driver not in the package"
  grep -qx 'extension/server/lib/dbt/LICENSES.txt' <<<"$LIST" || fail "the driver's licence texts are not in the package"
  ! grep -qx 'extension/binaries.json' <<<"$LIST" || fail "binaries.json should not be in the bundled package"
else
  ! grep -q '^extension/server/' <<<"$LIST" || fail "server/ is in the thin package"
  for file in binaries.json LICENSE.txt THIRD-PARTY-NOTICES.txt; do
    grep -qx "extension/$file" <<<"$LIST" || fail "$file not in the package"
  done
  grep -qix 'extension/changelog.md' <<<"$LIST" || fail "CHANGELOG.md not in the package"
  size="$(wc -c < "$VSIX" | tr -d '[:space:]')"
  [ "$size" -le "$MAX_THIN_BYTES" ] || fail "the thin package is $size bytes, over the $MAX_THIN_BYTES allowed"
fi
for file in language/jinja-sql.language-configuration.json syntaxes/jinja-sql.tmLanguage.json snippets/jinja-sql.json; do
  grep -qx "extension/$file" <<<"$LIST" || fail "$file not in the package"
done
! grep -Eq '\.(ts|tsx|map)$|node_modules/|(^|/)(src|dev|test)/' <<<"$LIST" || fail "sources, maps, dev harness or node_modules in the package"
echo "==> $VSIX ($(du -h "$VSIX" | cut -f1), $MODE)"
