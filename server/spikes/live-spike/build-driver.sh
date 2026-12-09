#!/usr/bin/env bash
# The driver is built by scripts/build-driver.sh, which applies the patches in
# scripts/driver-patches/. This forwards to it, so that one output path has one build.
set -euo pipefail
exec "$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)/scripts/build-driver.sh" "$@"
