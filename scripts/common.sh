# shellcheck shell=bash
# Shared by the scripts that build, find or use the dbt binary and the SingleStore driver. Sourced, never run:
#   source "$(dirname "${BASH_SOURCE[0]}")/common.sh"            (from scripts/)
#   source "$server/../scripts/common.sh"                       (from server/scripts/)
# It sets variables and defines functions and does nothing else.

DBT_S2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# The SingleStore ADBC driver is built from this upstream commit (plus scripts/driver-patches/): the one
# place that names it. scripts/build-driver.sh builds it, scripts/driver-licenses.sh documents it, and
# the scripts that look for a built driver derive its cache folder (driver/<short hash>/) from it.
# shellcheck disable=SC2034 # used by the scripts that source this file
DRIVER_UPSTREAM="https://github.com/singlestore-labs/singlestore-adbc-connector"
DRIVER_PINNED="acde89ba4cc520aeb048846e894419c54f2bf6a0"
# shellcheck disable=SC2034
DRIVER_PINNED_SHORT="${DRIVER_PINNED:0:7}"

# The cache root of every script that keeps anything between runs.
dbt_s2_cache_root() { printf '%s\n' "${DBT_S2_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2}"; }

# "<git url> <revision>" of the dbt fork that server/Cargo.toml builds from (its dbt-main line); fails when
# the line is not there in that form.
dbt_pin() {
  local line url rev
  line="$(grep -E '^dbt-main[[:space:]]*=' "$DBT_S2_ROOT/server/Cargo.toml" 2> /dev/null | head -n 1)" || true
  url="$(sed -n 's/.*[{,[:space:]]git[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' <<< "$line")"
  rev="$(sed -n 's/.*[{,[:space:]]rev[[:space:]]*=[[:space:]]*"\([0-9a-f]\{40\}\)".*/\1/p' <<< "$line")"
  [ -n "$url" ] && [ -n "$rev" ] || return 1
  printf '%s %s\n' "$url" "$rev"
}

# The dbt binary to use, or nothing: $DBT, else the one scripts/build-dbt.sh cached for the revision the
# server builds from, else the first dbt on PATH.
resolve_dbt() {
  local pin rev cached
  if [ -n "${DBT:-}" ]; then
    printf '%s\n' "$DBT"
    return 0
  fi
  if pin="$(dbt_pin)"; then
    rev="${pin#* }"
    cached="$(dbt_s2_cache_root)/dbt/$rev/bin/dbt"
    if [ -x "$cached" ]; then
      printf '%s\n' "$cached"
      return 0
    fi
  fi
  command -v dbt 2> /dev/null || true
}
