#!/usr/bin/env bash
# The dbt-s2 command line on copies of fixtures: the exit code and one line of the output of each call.
# Binary: extension/server/bin/dbt-s2, or the one in $DBT_S2_BIN. Exit 1 when a call differs.
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
BIN="$(realpath "${DBT_S2_BIN:-$REPO/extension/server/bin/dbt-s2}")"
[ -x "$BIN" ] || { echo "no binary at $BIN: run scripts/build-server.sh, or cargo build -p dbt-s2 in server/" >&2; exit 2; }

# On copies: dbt adds a line to the project's .gitignore.
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
for fixture in style_vault lint_vault mini_vault; do cp -r "$REPO/server/fixtures/$fixture" "$WORK/"; done
cd "$WORK"

failed=0
# expect <exit code> <text the output holds> <dbt-s2 arguments>
expect() {
  local want="$1" text="$2" output got
  shift 2
  output="$("$BIN" "$@" 2>&1)"
  got=$?
  if [ "$got" = "$want" ] && grep -qF -- "$text" <<<"$output"; then
    echo "ok    dbt-s2 $* (exit $got: $(grep -F -m1 -- "$text" <<<"$output" | cut -c1-80))"
  else
    echo "FAIL  dbt-s2 $*: exit $got (wanted $want), wanted \"$text\" in:" >&2
    head -n 5 <<<"$output" >&2
    failed=1
  fi
}

expect 0 "dbt-s2 " --version
expect 1 "chunk-no-key" lint --project lint_vault
expect 0 "No findings" lint --project mini_vault
expect 0 "18 changes by 10 rules" style --project style_vault
expect 1 "18 changes by 10 rules" style --project style_vault --check
expect 0 "alias-as" rules --project style_vault
expect 0 '"rules"' rules --project style_vault --format json
expect 0 "9 models, 9 compiled" corpus --project mini_vault
expect 0 "no problems" diagnose --project mini_vault models/staging/stg_customer_names.sql
expect 2 "unrecognized subcommand" nosuch
exit $failed
