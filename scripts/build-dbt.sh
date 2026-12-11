#!/usr/bin/env bash
# Builds the dbt binary that the live tests and the e2e `running` scenario drive: the jimvekemans/dbt fork
# at the revision server/Cargo.toml builds from (its dbt-main line), `cargo build --release -p dbt-sa-cli`,
# inside the bookworm image of scripts/build-server.sh (glibc 2.36). The SingleStore ADBC driver comes from
# scripts/build-driver.sh. Both are installed in the layout dbt searches (a lib/dbt/ folder above its own):
#   $DBT_S2_CACHE/dbt/<revision>/bin/dbt
#   $DBT_S2_CACHE/dbt/<revision>/lib/dbt/libadbc_driver_singlestore.so   (and LICENSES.txt)
# On stdout it prints one line and nothing else (every message goes to stderr), so that this works:
#   eval "$(scripts/build-dbt.sh)"        # export DBT=$DBT_S2_CACHE/dbt/<revision>/bin/dbt
# scripts/e2e.sh and server/scripts/fixture-warehouse.sh find that file without DBT being set.
#
# A second run finds both files and does nothing. THE FIRST RUN IS A COLD BUILD: it downloads about 630 crates
# and compiles about 710 (release profile): 8 minutes on 8 cores (cargo 7 of them, the driver half a minute), so
# start it in the background. It leaves about 3 GB under $DBT_S2_CACHE/dbt/build/ (the sources and the
# compiled dependencies, which a later revision reuses), 2 GB of downloads in bookworm/cargo (shared with
# build-server.sh) and 1 GB of Go caches in driver/; delete them to give the space back (Go makes its module
# cache read-only: chmod -R u+w driver before rm -rf).
#
# Env:
#   DBT_S2_CACHE        cache root (default: ${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2)
#   DBT_S2_BUILD_IMAGE  prebuilt build image (default: dbt-s2-build:bookworm-1.96, made by build-server.sh --image-only)
#   CARGO_BUILD_JOBS    parallel cargo jobs (default: host CPU count)
set -euo pipefail

case "${1:-}" in
  "") ;;
  -h|--help) sed -n '2,22p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
  *) echo "usage: $0 (see --help)" >&2; exit 2 ;;
esac

# Messages and the output of every command below go to stderr; the export line goes to the original stdout.
exec 3>&1 1>&2

for tool in docker git; do
  command -v "$tool" > /dev/null || { echo "$tool is needed and is not on PATH" >&2; exit 1; }
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$REPO/scripts/common.sh"

pin="$(dbt_pin)" || { echo "no dbt-main line with a git url and a 40-digit rev in $REPO/server/Cargo.toml" >&2; exit 1; }
URL="${pin% *}"
REV="${pin#* }"
CACHE_ROOT="$(dbt_s2_cache_root)"
mkdir -p "$CACHE_ROOT/dbt"
CACHE_ROOT="$(cd "$CACHE_ROOT" && pwd)"
DEST="$CACHE_ROOT/dbt/$REV"
BUILD="$CACHE_ROOT/dbt/build"
DRIVER_FILE=libadbc_driver_singlestore.so

default_jobs() {
  nproc 2> /dev/null || getconf _NPROCESSORS_ONLN 2> /dev/null || echo 4
}
JOBS="${CARGO_BUILD_JOBS:-$(default_jobs)}"

PLATFORM_ARGS=()
if [ "$(uname -m)" != "x86_64" ]; then
  PLATFORM_ARGS=(--platform "${DBT_S2_DOCKER_PLATFORM:-linux/amd64}")
elif [ -n "${DBT_S2_DOCKER_PLATFORM:-}" ]; then
  PLATFORM_ARGS=(--platform "$DBT_S2_DOCKER_PLATFORM")
fi

# What a cached driver was built from: the pinned commit and the patches applied to it.
driver_stamp() {
  printf '%s %s\n' "$DRIVER_PINNED" \
    "$(find "$REPO/scripts/driver-patches" -maxdepth 1 -name '*.patch' -print0 2> /dev/null | LC_ALL=C sort -z | xargs -0 -r cat | sha256sum | cut -c1-16)"
}
STAMP="$(driver_stamp)"

stage=""
trap '[ -z "$stage" ] || rm -rf "$stage"' EXIT

have_dbt=0
[ ! -x "$DEST/bin/dbt" ] || have_dbt=1
have_driver=0
if [ -s "$DEST/lib/dbt/$DRIVER_FILE" ] && [ "$(cat "$DEST/lib/dbt/.built-from" 2> /dev/null || true)" = "$STAMP" ]; then
  have_driver=1
fi

if [ "$have_dbt" = 1 ] && [ "$have_driver" = 1 ]; then
  echo "==> cached, nothing to build: $DEST"
  printf 'export DBT=%q\n' "$DEST/bin/dbt" >&3
  exit 0
fi

# The driver first: minutes, and it fails early when Go or the network is missing.
if [ "$have_driver" = 0 ]; then
  echo "==> SingleStore driver ${DRIVER_PINNED_SHORT} (scripts/build-driver.sh)"
  stage="$(mktemp -d "$CACHE_ROOT/dbt/.stage.XXXXXX")"
  DBT_S2_CACHE="$CACHE_ROOT" DBT_S2_DRIVER_OUT="$stage" "$REPO/scripts/build-driver.sh"
  printf '%s\n' "$STAMP" > "$stage/.built-from"
  chmod 755 "$stage"
  mkdir -p "$DEST/lib"
  rm -rf "$DEST/lib/dbt"
  mv "$stage" "$DEST/lib/dbt"
  stage=""
fi

if [ "$have_dbt" = 0 ]; then
  SRC="$BUILD/src"
  echo "==> jimvekemans/dbt at ${REV:0:12}: shallow fetch of $URL"
  mkdir -p "$BUILD/target" "$CACHE_ROOT/bookworm/cargo" "$CACHE_ROOT/bookworm/home"
  if [ "$(git -C "$SRC" rev-parse HEAD 2> /dev/null || true)" != "$REV" ]; then
    rm -rf "$SRC"
    mkdir -p "$SRC"
    git -C "$SRC" init -q
    GIT_TERMINAL_PROMPT=0 git -C "$SRC" fetch -q --depth 1 "$URL" "$REV" \
      || { echo "cannot fetch $REV from $URL; scripts/check-pins.sh says whether the fork still holds it" >&2; exit 1; }
    git -C "$SRC" -c advice.detachedHead=false checkout -q FETCH_HEAD
  fi
  [ "$(git -C "$SRC" rev-parse HEAD)" = "$REV" ] || { echo "$SRC is not at $REV" >&2; exit 1; }
  # The fork does not track a Cargo.lock. Starting from the server's, every dependency that both
  # workspaces use keeps the version the server already builds with; cargo resolves the rest.
  cp "$REPO/server/Cargo.lock" "$SRC/Cargo.lock"

  if [ -n "${DBT_S2_BUILD_IMAGE:-}" ]; then
    IMAGE="$DBT_S2_BUILD_IMAGE"
  else
    IMAGE="dbt-s2-build:bookworm-1.96"
    "$REPO/scripts/build-server.sh" --image-only
  fi
  # The toolchain the fork asks for, named so that rustup does not install the targets and components
  # that its rust-toolchain.toml lists on top of it.
  TOOLCHAIN_ARGS=()
  toolchain="$(sed -n 's/^channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$SRC/rust-toolchain.toml" 2> /dev/null | head -n 1)"
  [ -z "$toolchain" ] || TOOLCHAIN_ARGS=(-e "RUSTUP_TOOLCHAIN=$toolchain")

  echo "==> cargo build --release -p dbt-sa-cli (bookworm, $JOBS jobs): a cold build takes a long time"
  start=$(date +%s)
  docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" \
    -v "$SRC:/src" \
    -v "$CACHE_ROOT/bookworm/cargo:/cargo" \
    -v "$BUILD/target:/target" \
    -v "$CACHE_ROOT/bookworm/home:/tmp/home" \
    -e HOME=/tmp/home -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target \
    -e CARGO_BUILD_JOBS="$JOBS" -e CARGO_NET_GIT_FETCH_WITH_CLI=true "${TOOLCHAIN_ARGS[@]}" \
    -w /src "$IMAGE" \
    bash -c 'cargo build --release -p dbt-sa-cli && strip -o /target/dbt.stripped /target/release/dbt'
  echo "==> built in $(( $(date +%s) - start ))s ($(du -sh "$BUILD" | cut -f1) under $BUILD)"

  mkdir -p "$DEST/bin"
  install -m 0755 "$BUILD/target/dbt.stripped" "$DEST/bin/dbt.partial"
  mv -f "$DEST/bin/dbt.partial" "$DEST/bin/dbt"
fi

echo "==> $("$DEST/bin/dbt" --version 2>&1 | head -n 1): $DEST"
ls -l "$DEST/bin/dbt" "$DEST/lib/dbt/$DRIVER_FILE"
printf 'export DBT=%q\n' "$DEST/bin/dbt" >&3
