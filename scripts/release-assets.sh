#!/usr/bin/env bash
# The assets of release v<version> from what scripts/build-server.sh and scripts/build-driver.sh
# left in extension/server/: gzip copies, SHA256SUMS.txt, and extension/binaries.json, the file the
# thin package carries so that the extension knows what to download and what its checksums are.
# Output: dist/release/v<version>/ and extension/binaries.json (neither is committed).
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT="$REPO/extension"
VERSION="${1:-}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "usage: $0 <version>, for example 0.9.1" >&2; exit 2; }
command -v jq > /dev/null || { echo "jq is needed to write binaries.json" >&2; exit 1; }

BASE_URL="https://github.com/jimvekemans/dbt-s2/releases/download"
TARGET="linux-x64"
OUT="$REPO/dist/release/v$VERSION"

SERVER="$EXT/server/bin/dbt-s2"
DRIVER="$EXT/server/lib/dbt/libadbc_driver_singlestore.so"
LICENSES="$EXT/server/lib/dbt/LICENSES.txt"
SERVER_GZ="dbt-s2-$TARGET.gz"
DRIVER_GZ="libadbc_driver_singlestore-$TARGET.so.gz"
LICENSES_GZ="driver-LICENSES-$TARGET.txt.gz"

[ -x "$SERVER" ] || { echo "The server binary is missing: $SERVER. Run scripts/build-server.sh first." >&2; exit 1; }
for file in "$DRIVER" "$LICENSES"; do
  [ -s "$file" ] || { echo "Missing: $file. Run scripts/build-driver.sh first." >&2; exit 1; }
done
built="$("$SERVER" --version)"
[ "$built" = "dbt-s2 $VERSION" ] || { echo "$SERVER says \"$built\", not \"dbt-s2 $VERSION\": rebuild it with scripts/build-server.sh" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$OUT"

# gzip -n leaves the name and the time out, so the same input is the same bytes.
gz() { gzip -9 -n -c "$1" > "$OUT/$2"; }
gz "$SERVER" "$SERVER_GZ"
gz "$DRIVER" "$DRIVER_GZ"
gz "$LICENSES" "$LICENSES_GZ"
(cd "$OUT" && sha256sum "$SERVER_GZ" "$DRIVER_GZ" "$LICENSES_GZ" > SHA256SUMS.txt && sha256sum --check --quiet SHA256SUMS.txt)

# {file, sha256Gz, sha256, size}: the checksum of the download, then of the file it unpacks to and its size.
entry() {
  local source="$1" file="$2"
  jq -n --arg file "$file" \
    --arg sha256Gz "$(sha256sum "$OUT/$file" | cut -d' ' -f1)" \
    --arg sha256 "$(sha256sum "$source" | cut -d' ' -f1)" \
    --argjson size "$(stat -c %s "$source")" \
    '{file: $file, sha256Gz: $sha256Gz, sha256: $sha256, size: $size}'
}
jq -n --arg version "$VERSION" --arg baseUrl "$BASE_URL" --arg target "$TARGET" \
  --argjson server "$(entry "$SERVER" "$SERVER_GZ")" \
  --argjson driver "$(entry "$DRIVER" "$DRIVER_GZ")" \
  --argjson driverLicenses "$(entry "$LICENSES" "$LICENSES_GZ")" \
  '{version: $version, baseUrl: $baseUrl, targets: {($target): {server: $server, driver: $driver, driverLicenses: $driverLicenses}}}' \
  > "$EXT/binaries.json"

echo "==> check: each asset unpacks to the bytes and the size binaries.json names"
for kind in server driver driverLicenses; do
  read -r file sha256 size < <(jq -r ".targets[\"$TARGET\"].$kind | [.file, .sha256, .size] | @tsv" "$EXT/binaries.json")
  [ "$(gzip -dc "$OUT/$file" | sha256sum | cut -d' ' -f1)" = "$sha256" ] \
    && [ "$(gzip -dc "$OUT/$file" | wc -c)" = "$size" ] \
    || { echo "$file does not unpack to what binaries.json says" >&2; exit 1; }
done

ls -l "$OUT"
cat "$OUT/SHA256SUMS.txt"
echo "==> $EXT/binaries.json"
