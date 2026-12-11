#!/usr/bin/env bash
# Writes the licence texts of everything built into the bundled SingleStore driver to
# extension/server/lib/dbt/LICENSES.txt, next to the library. The module list comes from the
# library itself (`go version -m`), the texts from the module cache its build filled (populating
# missing modules from the pinned commit if run standalone). When scripts/driver-patches/ holds
# patches, the file names them and ends with their text: the Apache licence asks for the
# changes to be stated.
# Run by scripts/build-driver.sh (or standalone); fails when a module has no licence file. The folder
# holding the library and the file is extension/server/lib/dbt, or DBT_S2_DRIVER_OUT. The pinned commit
# is named once, in scripts/common.sh.
set -euo pipefail

for tool in docker git; do
  command -v "$tool" >/dev/null || { echo "$tool is needed and is not on PATH" >&2; exit 1; }
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$REPO/scripts/common.sh"
PINNED="$DRIVER_PINNED"
UPSTREAM="$DRIVER_UPSTREAM"
IMAGE="${DBT_S2_GO_IMAGE:-golang:1.26-bookworm}"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/driver"
# DBT_S2_DRIVER_OUT names the folder holding the library, as for scripts/build-driver.sh.
DRIVER_DIR="${DBT_S2_DRIVER_OUT:-$REPO/extension/server/lib/dbt}"
LIB="$DRIVER_DIR/libadbc_driver_singlestore.so"
OUT="$DRIVER_DIR/LICENSES.txt"
PATCHES="$REPO/scripts/driver-patches"

PLATFORM_ARGS=()
if [ "$(uname -m)" != "x86_64" ]; then
  PLATFORM_ARGS=(--platform "${DBT_S2_DOCKER_PLATFORM:-linux/amd64}")
elif [ -n "${DBT_S2_DOCKER_PLATFORM:-}" ]; then
  PLATFORM_ARGS=(--platform "$DBT_S2_DOCKER_PLATFORM")
fi

mkdir -p "$CACHE/gomodcache" "$(dirname "$OUT")"
CACHE="$(cd "$CACHE" && pwd)"
MODCACHE="$CACHE/gomodcache"

if [ -n "${DBT_S2_DRIVER_SRC:-}" ]; then
  [ -d "$DBT_S2_DRIVER_SRC" ] || { echo "DBT_S2_DRIVER_SRC does not exist: $DBT_S2_DRIVER_SRC" >&2; exit 1; }
  SRC="$(cd "$DBT_S2_DRIVER_SRC" && pwd)"
else
  SRC="$CACHE/src"
  if [ "$(git -C "$SRC" rev-parse HEAD 2> /dev/null || true)" != "$PINNED" ]; then
    echo "==> shallow clone of $UPSTREAM at ${PINNED:0:7} into $SRC"
    rm -rf "$SRC"; mkdir -p "$SRC"
    git -C "$SRC" init -q
    git -C "$SRC" fetch -q --depth 1 "$UPSTREAM" "$PINNED"
    git -C "$SRC" -c advice.detachedHead=false checkout -q FETCH_HEAD
  fi
fi

head="$(git -C "$SRC" rev-parse HEAD)"
[ "$head" = "$PINNED" ] || { echo "$SRC is at $head, expected $PINNED" >&2; exit 1; }

mapfile -t patches < <(find "$PATCHES" -maxdepth 1 -name '*.patch' 2> /dev/null | LC_ALL=C sort)

[ -f "$LIB" ] || { echo "no driver at $LIB; run scripts/build-driver.sh" >&2; exit 1; }
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" -e HOME=/tmp -v "${LIB}:/driver.so:ro" -v "${work}:/out" "$IMAGE" \
  bash -c 'go version -m /driver.so > /out/modules.txt && cp "$(go env GOROOT)/LICENSE" /out/go-LICENSE && go env GOVERSION > /out/go-version'

# The module cache spells an upper-case letter as "!" and its lower-case form.
escape_mod() {
  local s="$1" out="" i c
  for ((i = 0; i < ${#s}; i++)); do
    c="${s:i:1}"
    case "$c" in
      [A-Z]) out+="!${c,,}" ;;
      *) out+="$c" ;;
    esac
  done
  printf '%s' "$out"
}

# Populate missing modules in MODCACHE when run standalone without an earlier build-driver.sh run.
need_download=0
while read -r module version; do
  dir="$MODCACHE/$(escape_mod "$module")@$version"
  if [ ! -d "$dir" ]; then
    need_download=1
    break
  fi
done < <(awk '$1 == "dep" { print $2, $3 }' "$work/modules.txt")

if [ "$need_download" -eq 1 ]; then
  mkdir -p "$work/src"
  git -C "$SRC" archive "$PINNED" | tar -x -C "$work/src"
  git -C "$work/src" init -q
  for patch in "${patches[@]}"; do
    git -C "$work/src" apply "$patch" || { echo "$patch does not apply to ${PINNED:0:7}" >&2; exit 1; }
  done
  docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" \
    -v "$work/src:/src:ro" -v "$MODCACHE:/gomodcache" \
    -e HOME=/tmp -e GOMODCACHE=/gomodcache -e GOTOOLCHAIN=local \
    -w /src/go "$IMAGE" go mod download
fi

rule="$(printf '=%.0s' {1..88})"
section() { printf '\n%s\n%s\n%s\n\n' "$rule" "$1" "$rule"; }
{
  if [ ${#patches[@]} -eq 0 ]; then
    echo "libadbc_driver_singlestore.so is the SingleStore ADBC driver, built unchanged from"
    echo "github.com/singlestore-labs/singlestore-adbc-connector at commit $head"
  else
    echo "libadbc_driver_singlestore.so is the SingleStore ADBC driver, built from"
    echo "github.com/singlestore-labs/singlestore-adbc-connector at commit $head"
    echo "(with the changes named and given in full in the last section of this file)"
  fi
  echo "with $(cat "$work/go-version"). It contains the Go runtime and the modules listed below."
  echo "The licence text of each follows. Source code of the MPL-2.0 module"
  echo "github.com/memsql/go-singlestore-driver is available at that address."
  echo
  awk '$1 == "dep" { printf "  %s %s\n", $2, $3 }' "$work/modules.txt"
  section "singlestore-adbc-connector (the driver itself)"
  git -C "$SRC" show "$PINNED:LICENSE.txt"
  if git -C "$SRC" cat-file -e "$PINNED:NOTICE.txt" 2>/dev/null; then
    section "singlestore-adbc-connector: NOTICE"
    git -C "$SRC" show "$PINNED:NOTICE.txt"
  fi
  section "Go runtime and standard library ($(cat "$work/go-version"))"
  cat "$work/go-LICENSE"
} > "$work/LICENSES.txt"

missing=0
while read -r module version; do
  dir="$MODCACHE/$(escape_mod "$module")@$version"
  mapfile -t files < <(find "$dir" -maxdepth 1 -type f \( -iname 'LICEN[CS]E*' -o -iname 'COPYING*' -o -iname 'NOTICE*' \) 2> /dev/null | LC_ALL=C sort)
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

if [ ${#patches[@]} -gt 0 ]; then
  {
    section "Changes to the driver"
    echo "These patches were applied, in this order, to the source of the commit named at the top"
    echo "of this file before it was built:"
    echo
    printf '  %s\n' "${patches[@]##*/}"
    for patch in "${patches[@]}"; do
      section "patch: ${patch##*/}"
      cat "$patch"
    done
  } >> "$work/LICENSES.txt"
fi

install -m 0644 "$work/LICENSES.txt" "$OUT"
echo "==> $OUT: $(awk '$1 == "dep"' "$work/modules.txt" | wc -l) modules, $(wc -l < "$OUT") lines"
