#!/usr/bin/env bash
# Release build of dbt-s2 inside Debian bookworm (glibc 2.36), so it runs on older
# distributions and in the team's UBI 10 devcontainer. Output: extension/server/bin/dbt-s2.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PARSER="${DBT_S2_PARSER_DIR:-/home/jim/Documents/sqlparser-rs}"
CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/bookworm"
IMAGE="dbt-s2-build:bookworm-1.96"
OUT="$REPO/extension/server/bin/dbt-s2"
JOBS="${CARGO_BUILD_JOBS:-8}"

[ -d "$PARSER" ] || { echo "The sqlparser-rs checkout is missing: $PARSER (set DBT_S2_PARSER_DIR)" >&2; exit 1; }
mkdir -p "$CACHE/cargo" "$CACHE/target" "$CACHE/home" "$(dirname "$OUT")"

echo "==> build image $IMAGE"
docker build -q -t "$IMAGE" - <<'DOCKERFILE' >/dev/null
FROM rust:1.96-bookworm
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler libprotobuf-dev cmake pkg-config build-essential clang perl git binutils \
 && rm -rf /var/lib/apt/lists/* \
 && rustup toolchain install 1.96 --profile minimal --component rustfmt,clippy \
 && chmod -R a+rwX /usr/local/rustup
DOCKERFILE

echo "==> cargo build --release -p dbt-s2 (bookworm, $JOBS jobs)"
start=$(date +%s)
docker run --rm --user "$(id -u):$(id -g)" \
  -v "$REPO:$REPO" -v "$PARSER:$PARSER:ro" -v "$CACHE:$CACHE" \
  -e HOME="$CACHE/home" -e CARGO_HOME="$CACHE/cargo" -e CARGO_TARGET_DIR="$CACHE/target" \
  -e CARGO_BUILD_JOBS="$JOBS" -e RUST_TEST_THREADS="${RUST_TEST_THREADS:-8}" \
  -e CARGO_NET_GIT_FETCH_WITH_CLI=true \
  -w "$REPO/server" "$IMAGE" \
  bash -c 'cargo build --release --locked -p dbt-s2 && strip -o "$0" "$CARGO_TARGET_DIR/release/dbt-s2"' "$OUT"
echo "==> built in $(( $(date +%s) - start ))s: $OUT ($(du -h "$OUT" | cut -f1))"

echo "==> check: loads and indexes the mini_vault fixture in redhat/ubi10-minimal"
# On a copy: dbt adds a line to the project's .gitignore.
FIXTURE="$(mktemp -d)/mini_vault"
cp -r "$REPO/server/fixtures/mini_vault" "$FIXTURE"
trap 'rm -rf "$(dirname "$FIXTURE")"' EXIT
# Prints the version and the project line ("Project mini_vault: 9 models, 9 compiled, ...").
check() { "$1" --version && "$1" corpus --project "$2" 2>/dev/null | grep -E '^Project .*traced$'; }
docker run --rm --user "$(id -u):$(id -g)" -v "$REPO:$REPO:ro" -v "$FIXTURE:$FIXTURE" -e HOME=/tmp -w /tmp \
  redhat/ubi10-minimal:10.2 bash -c "$(declare -f check); check '$OUT' '$FIXTURE'"
echo "==> check: on this host"
check "$OUT" "$FIXTURE"
