#!/usr/bin/env bash
# Break-it runs at the command-line level: each case builds a broken copy of the
# mini_vault fixture, runs dbt-s2 on it, and records the exit code and what it said.
# A case fails when the output shows a panic or a backtrace, or does not name what it
# should (the file, node or variable).
#
#   server/scripts/breakit.sh [path/to/dbt-s2] [output dir]
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -n "${1:-}" ]; then
  BIN="$1"
elif [ -x "$HERE/../target/release/dbt-s2" ]; then
  BIN="$HERE/../target/release/dbt-s2"
elif [ -x "$HERE/../target/debug/dbt-s2" ]; then
  BIN="$HERE/../target/debug/dbt-s2"
else
  BIN="$(command -v dbt-s2 2>/dev/null || true)"
fi
[ -n "$BIN" ] && [ -x "$BIN" ] || { echo "breakit: no executable dbt-s2 found (pass path as arg 1 or build server/)" >&2; exit 2; }
OUT="${2:-${TMPDIR:-/tmp}/dbt-s2-breakit}"
FIXTURE="$HERE/../fixtures/mini_vault"
rm -rf "$OUT" && mkdir -p "$OUT"
export DBT_S2_FORMAT=text
pass=0
fail=0

fresh() { rm -rf "$OUT/$1" && cp -r "$FIXTURE" "$OUT/$1" && echo "$OUT/$1"; }

# case <name> <must-mention regex> -- <command...>
case_() {
  local name="$1" want="$2"; shift 3
  local log="$OUT/$name.log" start end code
  start=$(date +%s%N)
  timeout 120 bash -c '"$@"' _ "$@" >"$log" 2>&1 </dev/null
  code=$?
  end=$(date +%s%N)
  local verdict=pass why=""
  if grep -Eqi 'panicked at|stack backtrace|RUST_BACKTRACE' "$log"; then verdict=fail why="panic"; fi
  if [ "$code" = 124 ]; then verdict=fail why="timed out"; fi
  if [ -n "$want" ] && ! grep -Eq "$want" "$log"; then verdict=fail why="${why:+$why, }does not mention /$want/"; fi
  [ $verdict = pass ] && pass=$((pass + 1)) || fail=$((fail + 1))
  printf '%-5s %-34s exit %-3s %6s ms  %s\n' "$verdict" "$name" "$code" "$(((end - start) / 1000000))" "$why" | tee -a "$OUT/summary.txt"
  grep -v '^\[warn\] environment variable not set' "$log" | grep -E 'rror|×|│|warning|Project |untraced|reason' | head -4 | cut -c1-220 | sed 's/^/        /' | tee -a "$OUT/summary.txt"
}

corpus() { "$BIN" corpus --project "$1" --cache-dir "$OUT/cache-$(basename "$1")" "${@:2}"; }
trace() { "$BIN" trace --project "$1" --cache-dir "$OUT/cache-$(basename "$1")" --model "$2" --column "$3" "${@:4}"; }
export -f corpus trace
export BIN OUT
model() { mkdir -p "$1/models/breakit" && printf '%s\n' "$3" >"$1/models/breakit/$2.sql"; }

# ---- project
d="$OUT/empty" && mkdir -p "$d"
case_ no-dbt-project-yml 'dbt_project.yml' -- corpus "$d"
d=$(fresh missing-profile) && rm "$d/profiles.yml"
case_ missing-profile 'profiles.yml' -- corpus "$d"
d=$(fresh unknown-target)
case_ unknown-target 'nope' -- corpus "$d" --target nope
d=$(fresh cyclic-refs)
model "$d" cyc_a "select x from {{ ref('cyc_b') }}"
model "$d" cyc_b "select x from {{ ref('cyc_a') }}"
case_ cyclic-refs 'cyc_a|cyc_b' -- corpus "$d"
d=$(fresh disabled-models)
for i in $(seq 1 41); do model "$d" "off_$i" "{{ config(enabled=false) }} select 1 as x"; done
case_ disabled-41-models 'Project mini_vault' -- corpus "$d"

# ---- SQL
d=$(fresh syntax-error)
model "$d" broken "select a,
  b
from {{ ref('hub_customer') }}
where (a = 1
group by"
case_ syntax-error-mid-file 'broken' -- corpus "$d"
d=$(fresh macro-error)
printf '{%% macro bad_expr() -%%}\ncase when then end\n{%%- endmacro %%}\n' >"$d/macros/bad_expr.sql"
model "$d" uses_bad "select {{ bad_expr() }} as y from {{ ref('hub_customer') }}"
case_ error-inside-macro-expansion 'uses_bad' -- corpus "$d"
d=$(fresh empty-model)
model "$d" empty ""
case_ empty-model 'empty' -- corpus "$d"
d=$(fresh non-utf8)
mkdir -p "$d/models/breakit" && printf 'select \xff\xfe as x -- caf\xe9\n' >"$d/models/breakit/latin1.sql"
case_ non-utf8-bytes 'latin1' -- corpus "$d"
d=$(fresh big-model)
{
  echo "select"
  for i in $(seq 1 4996); do echo "    h.hub_customer_hkey as c$i,"; done
  echo "    h.customer_bk"
  echo "from {{ ref('hub_customer') }} as h"
} >"$d/models/big.sql"
case_ 5000-line-model 'Project mini_vault: 10 models' -- corpus "$d"
d=$(fresh duplicate-names)
model "$d" dupes "select h.customer_bk as a, h.hub_customer_hkey as a from {{ ref('hub_customer') }} as h"
case_ duplicate-output-names 'dupes' -- trace "$d" dupes a

# ---- Jinja
d=$(fresh undefined-macro)
model "$d" undef "select {{ no_such_macro() }} as x"
case_ undefined-macro 'no_such_macro' -- corpus "$d"
d=$(fresh env-var)
model "$d" envy "select '{{ env_var('BREAKIT_NOT_SET') }}' as x"
case_ missing-env-var-in-model 'BREAKIT_NOT_SET' -- corpus "$d"
d=$(fresh run-query)
model "$d" rq "{% set r = run_query('select 1') %}select 1 as x"
case_ run-query-at-compile-time 'Project mini_vault' -- corpus "$d"
d=$(fresh graph-nodes)
model "$d" gn "{% for n in graph.nodes.values() %}{% if loop.first %}select '{{ n.name }}' as first_node{% endif %}{% endfor %}"
case_ graph-nodes-loop 'first_node' -- trace "$d" gn first_node
d=$(fresh jinja-in-comment)
model "$d" cmt "/* {{ no_such_macro_in_comment() }} */ select 1 as x"
case_ jinja-inside-sql-comment 'no_such_macro_in_comment' -- corpus "$d"

# ---- lineage
d=$(fresh source-no-columns)
printf 'version: 2\nsources:\n  - name: bare\n    tables:\n      - name: t\n' >"$d/models/bare.yml"
model "$d" from_bare "select a, b from {{ source('bare', 't') }}"
case_ source-without-columns 'bare' -- trace "$d" from_bare a
d=$(fresh star-two-unknown)
model "$d" star2 "select * from unknown_one as u1 join unknown_two as u2 on u1.id = u2.id"
case_ star-over-two-unknown-tables 'star2' -- corpus "$d"
d=$(fresh ambiguous)
model "$d" amb "select hub_customer_hkey from {{ ref('hub_customer') }} as a join {{ ref('hub_customer') }} as b on a.customer_bk = b.customer_bk"
case_ ambiguous-column 'amb|ambiguous' -- trace "$d" amb hub_customer_hkey
d=$(fresh recursive-cte)
model "$d" rec "with recursive r as (select 1 as n union all select n + 1 from r where n < 5) select n from r"
case_ recursive-cte 'rec' -- trace "$d" rec n
d=$(fresh union-widths)
model "$d" uw "select 1 as a, 2 as b union all select 1 as a"
case_ union-different-widths 'uw' -- corpus "$d"

# ---- server data
d=$(fresh corrupt-cache)
corpus "$d" >/dev/null 2>&1
find "$OUT/cache-corrupt-cache" -type f | head -50 | while read -r f; do printf 'garbage\x00\xff' >"$f"; done
case_ corrupt-cache-files 'Project mini_vault: 9 models' -- corpus "$d"
d=$(fresh ro-cache) && mkdir -p "$OUT/ro-cache-dir" && chmod 555 "$OUT/ro-cache-dir"
case_ read-only-cache-dir 'ro-cache-dir' -- "$BIN" corpus --project "$d" --cache-dir "$OUT/ro-cache-dir/x"
chmod 755 "$OUT/ro-cache-dir"
d=$(fresh ro-gitignore) && sed -i '/dbt_internal_packages/d' "$d/.gitignore" && chmod 444 "$d/.gitignore"
case_ read-only-gitignore '\.gitignore' -- corpus "$d"
chmod 644 "$d/.gitignore"

# ---- CLI
case_ unknown-flag 'unexpected argument' -- "$BIN" corpus --no-such-flag
for sub in "" lsp lineage trace impact corpus compiled; do
  case_ "help-${sub:-top}" 'Usage' -- "$BIN" $sub --help
done
case_ non-tty-no-color 'Project mini_vault' -- env NO_COLOR=1 "$BIN" corpus --project "$FIXTURE" --cache-dir "$OUT/cache-nocolor"
if grep -q $'\e\[' "$OUT/non-tty-no-color.log"; then echo "fail  non-tty output has ANSI escapes" | tee -a "$OUT/summary.txt"; fail=$((fail + 1)); fi

echo "== $pass passed, $fail failed; logs in $OUT" | tee -a "$OUT/summary.txt"
[ "$fail" = 0 ]
