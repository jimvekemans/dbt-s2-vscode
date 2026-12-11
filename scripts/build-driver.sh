#!/usr/bin/env bash
# Builds the SingleStore ADBC driver from a shallow clone of the pinned upstream commit
# (or an explicit DBT_S2_DRIVER_SRC checkout at that commit), inside a Debian bookworm Go
# container, so the library needs glibc no newer than bookworm's 2.36. The build runs on a
# clean copy of the pinned commit with every scripts/driver-patches/*.patch applied in name
# order; a patch that does not apply stops the script, and with no patch files the library
# is built unchanged. Output: extension/server/lib/dbt/libadbc_driver_singlestore.so and
# extension/server/lib/dbt/LICENSES.txt (via scripts/driver-licenses.sh). Neither is
# committed (extension/.gitignore); scripts/package.sh puts both in the .vsix.
#
# The pinned commit is named once, in scripts/common.sh.
#
# Env:
#   DBT_S2_CACHE       cache root for source/Go caches (default: $HOME/.cache/dbt-s2)
#   DBT_S2_DRIVER_SRC  optional local checkout of singlestore-adbc-connector at the pinned commit
#   DBT_S2_DRIVER_OUT  folder for the library and LICENSES.txt (default: extension/server/lib/dbt);
#                      scripts/build-dbt.sh builds into the folder it caches
#   DBT_S2_GO_IMAGE    Go build container image (default: golang:1.26-bookworm)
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
# driver-licenses.sh, run at the end, reads the same variable.
DBT_S2_DRIVER_OUT="${DBT_S2_DRIVER_OUT:-$REPO/extension/server/lib/dbt}"
mkdir -p "$DBT_S2_DRIVER_OUT"
DBT_S2_DRIVER_OUT="$(cd "$DBT_S2_DRIVER_OUT" && pwd)"
export DBT_S2_DRIVER_OUT
BUNDLED="$DBT_S2_DRIVER_OUT/libadbc_driver_singlestore.so"
PATCHES="$REPO/scripts/driver-patches"

PLATFORM_ARGS=()
if [ "$(uname -m)" != "x86_64" ]; then
  PLATFORM_ARGS=(--platform "${DBT_S2_DOCKER_PLATFORM:-linux/amd64}")
elif [ -n "${DBT_S2_DOCKER_PLATFORM:-}" ]; then
  PLATFORM_ARGS=(--platform "$DBT_S2_DOCKER_PLATFORM")
fi

mkdir -p "$CACHE/gocache" "$CACHE/gomodcache" "$(dirname "$BUNDLED")"
CACHE="$(cd "$CACHE" && pwd)"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
BUILD_SRC="$WORK/src"
OUT_DIR="$WORK/out"
OUT="$OUT_DIR/libadbc_driver_singlestore.so"
mkdir -p "$BUILD_SRC" "$OUT_DIR"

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
export DBT_S2_DRIVER_SRC="$SRC"

head="$(git -C "$SRC" rev-parse HEAD)"
[ "$head" = "$PINNED" ] || { echo "$SRC is at $head, expected $PINNED" >&2; exit 1; }
[ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || { echo "$SRC has local changes" >&2; exit 1; }

# The copy holds the tracked files of the pinned commit and nothing else.
git -C "$SRC" archive "$PINNED" | tar -x -C "$BUILD_SRC"
git -C "$BUILD_SRC" init -q
mapfile -t patches < <(find "$PATCHES" -maxdepth 1 -name '*.patch' 2> /dev/null | LC_ALL=C sort)
for patch in "${patches[@]}"; do
  git -C "$BUILD_SRC" apply "$patch" || { echo "$patch does not apply to ${PINNED:0:7}" >&2; exit 1; }
  echo "==> patch applied: $(basename "$patch")"
done
[ ${#patches[@]} -gt 0 ] || echo "==> no driver patches: built unchanged"

need="$(sed -n 's/^go \([0-9.]*\)$/\1/p' "$BUILD_SRC/go/go.mod")"

echo "==> image $IMAGE, go.mod wants Go >= $need"
start=$(date +%s)
docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" \
  -v "$BUILD_SRC:/src:ro" \
  -v "$CACHE/gocache:/gocache" \
  -v "$CACHE/gomodcache:/gomodcache" \
  -v "$OUT_DIR:/out" \
  -e HOME=/tmp -e GOCACHE=/gocache -e GOMODCACHE=/gomodcache \
  -e GOTOOLCHAIN=local -e GOFLAGS=-mod=readonly -e CGO_ENABLED=1 -e NEED="$need" \
  -w /src/go "$IMAGE" bash -c '
    have="$(go env GOVERSION)"; have="${have#go}"
    [ "$(printf "%s\n%s\n" "$NEED" "$have" | sort -V | head -1)" = "$NEED" ] || { echo "Go $have < $NEED" >&2; exit 1; }
    echo "==> $(go version); $(gcc --version | head -1); $(ldd --version | head -1)"
    go build -buildvcs=false -tags driverlib -buildmode=c-shared -o /out/libadbc_driver_singlestore.so ./pkg
    rm -f /out/libadbc_driver_singlestore.h
    echo "==> ldd"
    ldd /out/libadbc_driver_singlestore.so
    echo "==> highest glibc symbol version"
    (objdump -T /out/libadbc_driver_singlestore.so | grep -o "GLIBC_[0-9.]*" || true) | sort -uV | tail -1
  '
echo "==> built in $(( $(date +%s) - start ))s"

install -m 0644 "$OUT" "$BUNDLED"
echo "==> wrote $BUNDLED"
ls -l "$BUNDLED"
sha256sum "$BUNDLED"
"$REPO/scripts/driver-licenses.sh"
