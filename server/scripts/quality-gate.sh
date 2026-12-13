#!/usr/bin/env bash
# The Rust quality gate (server/crates/kit-quality): file length, function length,
# complexity, nesting, parameters and a few house rules, ratcheted against
# server/quality-baseline.txt. Every argument goes to the program:
#
#   server/scripts/quality-gate.sh                     the code against the baseline
#   server/scripts/quality-gate.sh --update-baseline   ratchet down: rewrite the baseline
#   server/scripts/quality-gate.sh --help              each check, its limit, how it is counted
#
# It builds on syn alone, so it needs neither the workspace build nor its git dependencies,
# and it runs in seconds. Where systemd-run --user works, cargo runs in a scope capped at 10 GB
# so that systemd-oomd stops that scope and not the desktop session; elsewhere it runs as it is.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$HERE/.."

CAP=()
if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet true >/dev/null 2>&1; then
  CAP=(systemd-run --user --scope --quiet --collect -p MemoryMax=10G -p MemorySwapMax=1G --)
fi

exec ${CAP[@]+"${CAP[@]}"} env -u TMPDIR CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-10}" \
  cargo run --quiet --manifest-path crates/kit-quality/Cargo.toml -- "$@"
