#!/usr/bin/env bash
# Builds the SingleStore ADBC driver from /opt/singlestore-adbc-connector (read-only), or, where
# that checkout is absent, from a shallow clone of the pinned commit kept in the cache, inside a
# Debian bookworm Go container, so the library needs glibc no newer than bookworm's 2.36. The
# build runs on a copy of the pinned commit (in the cache) with every
# scripts/driver-patches/*.patch applied in name order; a patch that does not apply stops the
# script, and with no patch files the library is built unchanged. The library goes
# where dbt-s2 looks first after its setting: extension/server/lib/dbt/ (next to
# extension/server/bin/dbt-s2), with the licence texts of what it contains beside it
# (scripts/driver-licenses.sh). Neither is committed (extension/.gitignore); scripts/package.sh
# puts both in the .vsix.
# Output: ~/.cache/dbt-s2/driver/<rev>/libadbc_driver_singlestore.so and the copy.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="${DBT_S2_DRIVER_SRC:-/opt/singlestore-adbc-connector}"
PINNED="acde89ba4cc520aeb048846e894419c54f2bf6a0"
UPSTREAM="https://github.com/singlestore-labs/singlestore-adbc-connector"
IMAGE="${DBT_S2_GO_IMAGE:-golang:1.26-bookworm}"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/driver"
OUT_DIR="$CACHE/${PINNED:0:7}"
OUT="$OUT_DIR/libadbc_driver_singlestore.so"
BUNDLED="$REPO/extension/server/lib/dbt/libadbc_driver_singlestore.so"
PATCHES="$REPO/scripts/driver-patches"
BUILD_SRC="$CACHE/build-src"

if [ ! -d "$SRC" ]; then
  SRC="$CACHE/src"
  if [ "$(git -C "$SRC" rev-parse HEAD 2> /dev/null || true)" != "$PINNED" ]; then
    echo "==> shallow clone of $UPSTREAM at ${PINNED:0:7} into $SRC"
    rm -rf "$SRC"; mkdir -p "$SRC"
    git -C "$SRC" init -q
    git -C "$SRC" fetch -q --depth 1 "$UPSTREAM" "$PINNED"
    git -C "$SRC" -c advice.detachedHead=false checkout -q FETCH_HEAD
  fi
fi
export DBT_S2_DRIVER_SRC="$SRC"

head="$(git -C "$SRC" rev-parse HEAD)"
[ "$head" = "$PINNED" ] || { echo "$SRC is at $head, expected $PINNED" >&2; exit 1; }
[ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || { echo "$SRC has local changes" >&2; exit 1; }

# The copy holds the tracked files of the pinned commit and nothing else.
rm -rf "$BUILD_SRC"; mkdir -p "$BUILD_SRC"
git -C "$SRC" archive "$PINNED" | tar -x -C "$BUILD_SRC"
git -C "$BUILD_SRC" init -q
mapfile -t patches < <(find "$PATCHES" -maxdepth 1 -name '*.patch' 2> /dev/null | LC_ALL=C sort)
for patch in "${patches[@]}"; do
  git -C "$BUILD_SRC" apply "$patch" || { echo "$patch does not apply to ${PINNED:0:7}" >&2; exit 1; }
  echo "==> patch applied: $(basename "$patch")"
done
[ ${#patches[@]} -gt 0 ] || echo "==> no driver patches: built unchanged"

need="$(sed -n 's/^go \([0-9.]*\)$/\1/p' "$BUILD_SRC/go/go.mod")"
mkdir -p "$CACHE/gocache" "$CACHE/gomodcache" "$CACHE/home" "$OUT_DIR"

echo "==> image $IMAGE, go.mod wants Go >= $need"
start=$(date +%s)
docker run --rm --user "$(id -u):$(id -g)" \
  -v "$BUILD_SRC:/src:ro" -v "$CACHE:$CACHE" \
  -e HOME="$CACHE/home" -e GOCACHE="$CACHE/gocache" -e GOMODCACHE="$CACHE/gomodcache" \
  -e GOTOOLCHAIN=local -e GOFLAGS=-mod=readonly -e CGO_ENABLED=1 -e NEED="$need" -e OUT="$OUT" \
  -w /src/go "$IMAGE" bash -c '
    have="$(go env GOVERSION)"; have="${have#go}"
    [ "$(printf "%s\n%s\n" "$NEED" "$have" | sort -V | head -1)" = "$NEED" ] || { echo "Go $have < $NEED" >&2; exit 1; }
    echo "==> $(go version); $(gcc --version | head -1); $(ldd --version | head -1)"
    go build -buildvcs=false -tags driverlib -buildmode=c-shared -o "$OUT" ./pkg'
rm -f "${OUT%.so}.h"
echo "==> built in $(( $(date +%s) - start ))s: $OUT"
ls -l "$OUT"
sha256sum "$OUT"
echo "==> ldd"
ldd "$OUT"
echo "==> highest glibc symbol version"
objdump -T "$OUT" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1

mkdir -p "$(dirname "$BUNDLED")"
install -m 0644 "$OUT" "$BUNDLED"
echo "==> copied to $BUNDLED"
"$REPO/scripts/driver-licenses.sh"
