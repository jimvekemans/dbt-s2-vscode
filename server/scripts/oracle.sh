#!/usr/bin/env bash
# Oracle: do the output columns dbt-s2 infers match the columns SingleStore creates?
#
# Usage (any directory):
#   SINGLESTORE_PASSWORD=... server/scripts/oracle.sh [--project DIR] [--keep]
#
# Env: SINGLESTORE_HOST (127.0.0.1), SINGLESTORE_PORT (3306), SINGLESTORE_USER (root),
#      SINGLESTORE_PASSWORD (required), DBT_S2_ORACLE_DATABASE (dbt_s2_fixture),
#      SINGLESTORE_CONTAINER (singlestore): its client creates, seeds, dumps and drops
#      the database, DBT (/opt/dbt/target/release/dbt): the dbt fork,
#      DBT_S2 (server/target/debug/dbt-s2).
#
# Steps: create the database, run the project's seed/sources.sql in it, `dbt run`, dump
# information_schema.columns, then `dbt-s2 corpus --actual-columns` on that dump.
# Exit 0 when every model matches. The database is dropped unless --keep is given.
set -uo pipefail

server="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
project="$server/fixtures/oracle_probe"
keep=0
while [ $# -gt 0 ]; do
  case "$1" in
    --project) project="$(realpath "$2")"; shift 2 ;;
    --keep) keep=1; shift ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
: "${SINGLESTORE_HOST:=127.0.0.1}" "${SINGLESTORE_PORT:=3306}" "${SINGLESTORE_USER:=root}"
: "${DBT_S2_ORACLE_DATABASE:=dbt_s2_fixture}" "${SINGLESTORE_CONTAINER:=singlestore}"
: "${DBT:=/opt/dbt/target/release/dbt}" "${DBT_S2:=$server/target/debug/dbt-s2}"
if [ -z "${SINGLESTORE_PASSWORD:-}" ]; then echo "set SINGLESTORE_PASSWORD" >&2; exit 2; fi
if [ ! -x "$DBT" ]; then echo "no dbt fork at $DBT (set DBT)" >&2; exit 2; fi
if [ ! -x "$DBT_S2" ]; then echo "no dbt-s2 at $DBT_S2; run: cargo build -p dbt-s2" >&2; exit 2; fi
export SINGLESTORE_HOST SINGLESTORE_PORT SINGLESTORE_USER SINGLESTORE_PASSWORD
export DBT_S2_ORACLE_DATABASE DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true
database="$DBT_S2_ORACLE_DATABASE"

work="$(mktemp -d -t dbt-s2-oracle.XXXXXX)"
log="$work/oracle.log"
sql() { # sql [client options...] < statements; the password travels as MYSQL_PWD
  MYSQL_PWD="$SINGLESTORE_PASSWORD" docker exec -i -e MYSQL_PWD "$SINGLESTORE_CONTAINER" \
    singlestore -u"$SINGLESTORE_USER" "$@" 2> >(grep -v -e getopt >&2)
}

echo "project:  $project"
echo "database: $database on $SINGLESTORE_HOST:$SINGLESTORE_PORT"
echo "work:     $work"

if [ "$(echo "select count(*) from information_schema.schemata where schema_name = '$database'" | sql -N)" != 0 ]; then
  echo "database $database already exists, and the oracle drops its database when done." >&2
  echo "Run server/scripts/fixture-warehouse.sh down first, or set DBT_S2_ORACLE_DATABASE." >&2
  exit 2
fi
echo "create database $database" | sql || exit 2
sql "$database" < "$project/seed/sources.sql" || { echo "seeding failed" >&2; exit 2; }

"$DBT" run --project-dir "$project" --profiles-dir "$project" \
  --target-path "$work/target" > "$log" 2>&1
dbt_status=$?
grep -E 'Finished|ERROR|error\[' "$log" | tail -n 5
[ "$dbt_status" -eq 0 ] || echo "dbt run failed ($dbt_status); comparing what was built"

actual="$work/actual_columns.tsv"
sql --batch "$database" > "$actual" <<EOF || exit 2
select table_schema, table_name, column_name, ordinal_position
from information_schema.columns
where table_schema = '$database'
order by table_name, ordinal_position
EOF

"$DBT_S2" corpus --project "$project" --actual-columns "$actual" \
  --report "$work/corpus.json"
compare_status=$?

if [ "$keep" -eq 1 ]; then
  echo "kept database $database and $work"
else
  echo "drop database if exists $database" | sql
  rm -rf "$work"
fi
[ "$dbt_status" -eq 0 ] && [ "$compare_status" -eq 0 ]
