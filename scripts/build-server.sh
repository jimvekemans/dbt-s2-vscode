#!/usr/bin/env bash
# Release build of dbt-s2 inside Debian bookworm (glibc 2.36), so it runs on older
# distributions and in UBI 10 containers. Output: extension/server/bin/dbt-s2.
#
# Env:
#   DBT_S2_CACHE          cache root (default: $HOME/.cache/dbt-s2)
#   DBT_S2_BUILD_IMAGE    prebuilt build image override (default builds dbt-s2-build:bookworm-1.96)
#   DBT_S2_CHECK_IMAGE    runtime check image (default: redhat/ubi10-minimal:10.2)
#   CARGO_BUILD_JOBS      parallel cargo jobs (default: host CPU count)
#   RUN_UBI_CHECK         1 (default) to smoke-test in UBI 10 container, 0 to skip
#   RUN_HOST_CHECK        1 to also run the smoke check on the host (default: 0)
set -euo pipefail

[ $# -le 1 ] || { echo "usage: $0 [--image-only]" >&2; exit 2; }
IMAGE_ONLY=0
if [ "${1:-}" = "--image-only" ]; then
  IMAGE_ONLY=1
elif [ $# -ne 0 ]; then
  echo "usage: $0 [--image-only]" >&2
  exit 2
fi

command -v docker >/dev/null || { echo "docker is needed and is not on PATH" >&2; exit 1; }

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/bookworm"
OUT="$REPO/extension/server/bin/dbt-s2"
UBI_IMAGE="${DBT_S2_CHECK_IMAGE:-redhat/ubi10-minimal:10.2}"

default_jobs() {
  nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4
}
JOBS="${CARGO_BUILD_JOBS:-$(default_jobs)}"

PLATFORM_ARGS=()
if [ "$(uname -m)" != "x86_64" ]; then
  PLATFORM_ARGS=(--platform "${DBT_S2_DOCKER_PLATFORM:-linux/amd64}")
elif [ -n "${DBT_S2_DOCKER_PLATFORM:-}" ]; then
  PLATFORM_ARGS=(--platform "$DBT_S2_DOCKER_PLATFORM")
fi

mkdir -p "$CACHE/cargo" "$CACHE/target" "$CACHE/home" "$(dirname "$OUT")"
CACHE="$(cd "$CACHE" && pwd)"

if [ -n "${DBT_S2_BUILD_IMAGE:-}" ]; then
  IMAGE="$DBT_S2_BUILD_IMAGE"
else
  IMAGE="dbt-s2-build:bookworm-1.96"
  echo "==> build image $IMAGE"
  docker build -q "${PLATFORM_ARGS[@]}" -t "$IMAGE" - <<'DOCKERFILE' >/dev/null
FROM rust:1.96-bookworm
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler libprotobuf-dev cmake pkg-config build-essential clang perl git binutils \
 && rm -rf /var/lib/apt/lists/* \
 && rustup toolchain install 1.96 --profile minimal --component rustfmt,clippy \
 && chmod -R a+rwX /usr/local/rustup
DOCKERFILE
fi

[ "$IMAGE_ONLY" -eq 0 ] || exit 0

echo "==> cargo build --release -p dbt-s2 (bookworm, $JOBS jobs)"
start=$(date +%s)
docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" \
  -v "$REPO:/repo" \
  -v "$CACHE/cargo:/cargo" \
  -v "$CACHE/target:/target" \
  -v "$CACHE/home:/tmp/home" \
  -e HOME=/tmp/home -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target \
  -e CARGO_BUILD_JOBS="$JOBS" -e RUST_TEST_THREADS="${RUST_TEST_THREADS:-$JOBS}" \
  -e CARGO_NET_GIT_FETCH_WITH_CLI=true \
  -w /repo/server "$IMAGE" \
  bash -c 'cargo build --release --locked -p dbt-s2 && strip -o /target/dbt-s2.stripped /target/release/dbt-s2 && install -m 0755 /target/dbt-s2.stripped /repo/extension/server/bin/dbt-s2'
echo "==> built in $(( $(date +%s) - start ))s: $OUT ($(du -h "$OUT" | cut -f1))"

# On a copy: dbt adds a line to the project's .gitignore.
FIXTURE="$(mktemp -d)/mini_vault"
cp -r "$REPO/server/fixtures/mini_vault" "$FIXTURE"
trap 'rm -rf "$(dirname "$FIXTURE")"' EXIT
# Prints the version and the project line ("Project mini_vault: 9 models, 9 compiled, ...").
check() { "$1" --version && "$1" corpus --project "$2" 2>/dev/null | grep -E '^Project .*traced$'; }

if [ "${RUN_UBI_CHECK:-1}" = "1" ]; then
  echo "==> check: loads and indexes the mini_vault fixture in $UBI_IMAGE"
  docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" \
    -v "$OUT:/tmp/dbt-s2:ro" -v "$FIXTURE:/tmp/mini_vault" \
    -e HOME=/tmp -w /tmp \
    "$UBI_IMAGE" bash -c "$(declare -f check); check /tmp/dbt-s2 /tmp/mini_vault"
else
  echo "==> skip UBI check (RUN_UBI_CHECK=${RUN_UBI_CHECK})"
fi

if [ "${RUN_HOST_CHECK:-0}" = "1" ]; then
  if [ "$(uname -s)" = "Linux" ] && [ "$(uname -m)" = "x86_64" ]; then
    echo "==> check: on this host (RUN_HOST_CHECK=1)"
    check "$OUT" "$FIXTURE"
  else
    echo "==> skip host check: incompatible host ($(uname -s)/$(uname -m))"
  fi
fi
