#!/usr/bin/env bash
# Writes the licence texts of everything built into the bundled SingleStore driver to
# extension/server/lib/dbt/LICENSES.txt, next to the library. The module list comes from the
# library itself (`go version -m`), the texts from the module cache its build filled.
# Run by scripts/build-driver.sh; fails when a module has no licence file.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="${DBT_S2_DRIVER_SRC:-/opt/singlestore-adbc-connector}"
IMAGE="${DBT_S2_GO_IMAGE:-golang:1.26-bookworm}"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/driver"
[ -d "$SRC" ] || SRC="$CACHE/src"
LIB="$REPO/extension/server/lib/dbt/libadbc_driver_singlestore.so"
OUT="$REPO/extension/server/lib/dbt/LICENSES.txt"
MODCACHE="$CACHE/gomodcache"

[ -f "$LIB" ] || { echo "no driver at $LIB; run scripts/build-driver.sh" >&2; exit 1; }
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp -v "${LIB}:/driver.so:ro" -v "${work}:/out" "$IMAGE" \
  bash -c 'go version -m /driver.so > /out/modules.txt && cp "$(go env GOROOT)/LICENSE" /out/go-LICENSE && go env GOVERSION > /out/go-version'

rule="$(printf '=%.0s' {1..88})"
section() { printf '\n%s\n%s\n%s\n\n' "$rule" "$1" "$rule"; }
{
  echo "libadbc_driver_singlestore.so is the SingleStore ADBC driver, built unchanged from"
  echo "github.com/singlestore-labs/singlestore-adbc-connector at commit $(git -C "$SRC" rev-parse HEAD)"
  echo "with $(cat "$work/go-version"). It contains the Go runtime and the modules listed below."
  echo "The licence text of each follows. Source code of the MPL-2.0 module"
  echo "github.com/memsql/go-singlestore-driver is available at that address."
  echo
  awk '$1 == "dep" { printf "  %s %s\n", $2, $3 }' "$work/modules.txt"
  section "singlestore-adbc-connector (the driver itself)"
  cat "$SRC/LICENSE.txt"
  [ ! -f "$SRC/NOTICE.txt" ] || { section "singlestore-adbc-connector: NOTICE"; cat "$SRC/NOTICE.txt"; }
  section "Go runtime and standard library ($(cat "$work/go-version"))"
  cat "$work/go-LICENSE"
} > "$work/LICENSES.txt"

missing=0
while read -r module version; do
  # The module cache spells an upper-case letter as "!" and its lower-case form.
  dir="$MODCACHE/$(sed 's/[A-Z]/!\L&/g' <<<"$module")@$version"
  mapfile -t files < <(find "$dir" -maxdepth 1 -type f \( -iname 'LICEN[CS]E*' -o -iname 'COPYING*' -o -iname 'NOTICE*' \) 2> /dev/null | sort)
  if [ ${#files[@]} -eq 0 ]; then
    echo "no licence file for $module $version in $dir" >&2
    missing=$((missing + 1))
    continue
  fi
  for file in "${files[@]}"; do
    section "$module $version: $(basename "$file")" >> "$work/LICENSES.txt"
    cat "$file" >> "$work/LICENSES.txt"
  done
done < <(awk '$1 == "dep" { print $2, $3 }' "$work/modules.txt")
[ "$missing" -eq 0 ] || { echo "$missing modules without a licence file; $OUT not written" >&2; exit 1; }

install -m 0644 "$work/LICENSES.txt" "$OUT"
echo "==> $OUT: $(awk '$1 == "dep"' "$work/modules.txt" | wc -l) modules, $(wc -l < "$OUT") lines"
