#!/usr/bin/env bash
# Builds the docker image the ignored `the_real_sqlfmt_*` tests of s2-format run sqlfmt
# in: a slim Python with sqlfmt 0.30.0 and its Jinja formatting, `sqlfmt` on the PATH.
# 0.30.0 is the version that wrote server/fixtures/edit/format/after.sql (see
# server/fixtures/edit/goldens/format.md). Running it again is cheap: docker reuses its
# cached layers, and builds again only when this file or the version changes.
#
# Standard output is the one line that names the image, and nothing else:
#   export DBT_S2_SQLFMT_IMAGE=dbt-s2-sqlfmt:0.30.0
# so `eval "$(scripts/sqlfmt-image.sh)"` sets it. Progress goes to standard error, and
# the docker build log only when the build fails.
# Then: (cd server && cargo test -p s2-format -- --ignored)
#
# Env:
#   DBT_S2_SQLFMT_VERSION  sqlfmt version to install (default: 0.30.0, the one the goldens
#                          record; another one is for finding out what a release changed)
set -euo pipefail

[ $# -eq 0 ] || { echo "usage: $0" >&2; exit 2; }
command -v docker >/dev/null || { echo "docker is needed and is not on PATH" >&2; exit 1; }

VERSION="${DBT_S2_SQLFMT_VERSION:-0.30.0}"
case "$VERSION" in
  *[!0-9A-Za-z.]*) echo "DBT_S2_SQLFMT_VERSION is not a version: $VERSION" >&2; exit 2 ;;
esac
IMAGE="dbt-s2-sqlfmt:$VERSION"

build_image() {
  docker build --progress=plain --build-arg "SQLFMT_VERSION=$VERSION" -t "$IMAGE" - <<'DOCKERFILE'
FROM python:3.12-slim-bookworm
ARG SQLFMT_VERSION
ENV PIP_NO_CACHE_DIR=1 PIP_DISABLE_PIP_VERSION_CHECK=1
RUN pip install "shandy-sqlfmt[jinjafmt]==${SQLFMT_VERSION}" && sqlfmt --version
DOCKERFILE
}

LOG="$(mktemp)"
trap 'rm -f "$LOG"' EXIT
echo "==> build image $IMAGE" >&2
build_image >"$LOG" 2>&1 || { cat "$LOG" >&2; echo "building $IMAGE failed" >&2; exit 1; }

echo "export DBT_S2_SQLFMT_IMAGE=$IMAGE"
