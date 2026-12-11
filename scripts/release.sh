#!/usr/bin/env bash
# Release v<version> of dbt S2, from this machine:
#   scripts/release.sh <version> [--publish] [--allow-dirty]
# Builds the server and the driver, writes the release assets, creates the GitHub release of the
# public repository with them (a draft unless --publish), checks that every asset downloads with
# the sha256 that binaries.json names, and cuts the thin package. It prints the commands that
# publish; it never publishes to the Marketplace itself.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SLUG="jimvekemans/dbt-s2"
usage() { echo "usage: $0 <version> [--publish] [--allow-dirty]" >&2; exit 2; }

VERSION="${1:-}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
shift
PUBLISH=false
DIRTY=false
for arg in "$@"; do
  case "$arg" in
    --publish) PUBLISH=true ;;
    --allow-dirty) DIRTY=true ;;
    *) usage ;;
  esac
done
TAG="v$VERSION"
VSIX="$REPO/extension/dbt-s2-linux-x64-$VERSION.vsix"
cd "$REPO"

echo "==> checks before anything is built"
for tool in gh jq docker node npx git curl gzip unzip sha256sum; do
  command -v "$tool" > /dev/null || { echo "$tool is needed and is not on PATH" >&2; exit 1; }
done
"$DIRTY" || git diff --quiet HEAD || { echo "tracked files have uncommitted changes; commit them, or pass --allow-dirty" >&2; exit 1; }
scripts/check-versions.sh "$VERSION" > /dev/null
scripts/check-pins.sh
scripts/github-release.sh check "$VERSION"
if command -v cargo > /dev/null && command -v python3 > /dev/null; then
  scripts/third-party-notices.py --check
else
  scripts/build-server.sh --image-only
  CACHE="${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}/bookworm"
  mkdir -p "$CACHE/cargo" "$CACHE/home"
  CACHE="$(cd "$CACHE" && pwd)"
  PLATFORM_ARGS=()
  if [ "$(uname -m)" != "x86_64" ]; then
    PLATFORM_ARGS=(--platform "${DBT_S2_DOCKER_PLATFORM:-linux/amd64}")
  fi
  docker run --rm --user "$(id -u):$(id -g)" "${PLATFORM_ARGS[@]}" \
    -v "$REPO:/repo" -v "$CACHE/cargo:/cargo" -v "$CACHE/home:/tmp/home" \
    -e HOME=/tmp/home -e CARGO_HOME=/cargo -e CARGO_NET_GIT_FETCH_WITH_CLI=true \
    -w /repo "${DBT_S2_BUILD_IMAGE:-dbt-s2-build:bookworm-1.96}" \
    python3 scripts/third-party-notices.py --check
fi

echo "==> build"
scripts/build-server.sh
scripts/build-driver.sh
scripts/release-assets.sh "$VERSION"

if "$PUBLISH"; then scripts/github-release.sh create "$VERSION" --publish; else scripts/github-release.sh create "$VERSION"; fi

echo "==> thin package"
scripts/package.sh --mode thin

echo
echo "Done. Nothing is on the Marketplace. To publish:"
step=1
if ! "$PUBLISH"; then
  echo "  $step. gh release edit $TAG --repo $SLUG --draft=false     (the extension downloads from the release, so this comes first)"
  step=2
fi
printf '  %s. (cd %q && npx --no-install vsce publish --packagePath %q)\n' "$step" "$REPO/extension" "$VSIX"
