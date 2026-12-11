#!/usr/bin/env bash
# The local test warehouse for live mode: two synthetic databases and two test users in the
# local SingleStore container.
#
# Usage: server/scripts/fixture-warehouse.sh <command>
#   up            create everything below; refuses when a name exists that it did not create
#   down          drop exactly what `up` created, and nothing else
#   status        what exists, and whether this script created it
#   fingerprint   tables, row counts, column and content checksums of the fixture (read-only)
#   run [--as dev|ro] -- <command...>
#                 run a command with the live-test environment set. Exit 1 when the
#                 fingerprint differs afterwards or a data-changing statement ran meanwhile.
#   workspace <dir> [--as dev|ro]
#                 copy fixtures/live_shop to the new folder <dir> with a .env (mode 600) for
#                 the test user (default ro), to open in VS Code and go live by hand
#
# Creates: database dbt_s2_fixture (fixtures/live/warehouse/*.sql), database dbt_s2_scale
# (1,000 empty tables), user dbt_s2_dev (all privileges on dbt_s2_fixture, select on
# dbt_s2_scale) and user dbt_s2_ro (select on both). Their random passwords are kept in
# ${DBT_S2_LIVE_STATE:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2/live}/<user>.env (mode 600)
# and never printed.
# Then the dbt fork builds the models of fixtures/live_shop in dbt_s2_fixture as dbt_s2_dev
# (target run, full refresh). stg_customers and customer_orders stay unbuilt on purpose:
# they are the fixture's missing upstream.
#
# Without a SingleStore of your own: eval "$(server/scripts/singlestore-dev.sh up)" starts one in a container
# of its own and exports SINGLESTORE_CONTAINER and SINGLESTORE_PORT for it; eval "$(scripts/build-dbt.sh)"
# builds the dbt fork this script needs and exports DBT.
#
# Env: SINGLESTORE_ADMIN_PASSWORD (up, down and status), SINGLESTORE_ADMIN_USER (root),
#      SINGLESTORE_HOST (127.0.0.1), SINGLESTORE_PORT (3306),
#      SINGLESTORE_CONTAINER (singlestore; empty uses SINGLESTORE_CLIENT directly),
#      DBT (the dbt binary; if unset the build of scripts/build-dbt.sh, else dbt on PATH),
#      DBT_S2_DRIVER (the driver file tests load; if unset the pinned build in the cache, the one
#      beside dbt, or the one scripts/build-driver.sh left in extension/server/lib/dbt),
#      DBT_S2_CACHE / DBT_S2_LIVE_STATE / DBT_S2_LIVE_ENV.
# `run` sets for the command: DBT_S2_LIVE_TESTS=1, SINGLESTORE_HOST, SINGLESTORE_PORT,
#      SINGLESTORE_USER, SINGLESTORE_PASS, SINGLESTORE_DB, DBT_S2_SCALE_DB, DBT_S2_DRIVER.
#      The admin password is not passed on.
set -euo pipefail

server="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$server/../scripts/common.sh"
warehouse="$server/fixtures/live/warehouse"
shop="$server/fixtures/live_shop"
unbuilt="stg_customers+"
cache_root="$(dbt_s2_cache_root)"
state="${DBT_S2_LIVE_STATE:-$cache_root/live}"
record="$state/created.txt"
fixture_db="${DBT_S2_FIXTURE_DB:-dbt_s2_fixture}"
scale_db="${DBT_S2_SCALE_DB:-dbt_s2_scale}"
dev_user="${DBT_S2_DEV_USER:-dbt_s2_dev}"
ro_user="${DBT_S2_RO_USER:-dbt_s2_ro}"
scale_tables=1000
: "${SINGLESTORE_HOST:=127.0.0.1}" "${SINGLESTORE_PORT:=3306}" "${SINGLESTORE_ADMIN_USER:=root}"
SINGLESTORE_CONTAINER="${SINGLESTORE_CONTAINER-singlestore}"

resolve_driver() {
  local candidate dbt_dir lib=libadbc_driver_singlestore.so
  if [ -n "${DBT_S2_DRIVER:-}" ]; then
    printf '%s\n' "$DBT_S2_DRIVER"
    return 0
  fi
  local candidates=("$cache_root/driver/$DRIVER_PINNED_SHORT/$lib" "$cache_root"/driver/*/"$lib")
  if [ -n "$DBT" ]; then # the lib/dbt/ that dbt itself looks in: up to two folders above its own
    dbt_dir="$(dirname "$DBT")"
    candidates+=("$dbt_dir/lib/dbt/$lib" "$dbt_dir/../lib/dbt/$lib" "$dbt_dir/../../lib/dbt/$lib")
  fi
  candidates+=("$server/../extension/server/lib/dbt/$lib")
  for candidate in "${candidates[@]}"; do
    [ -f "$candidate" ] && { printf '%s\n' "$candidate"; return 0; }
  done
  printf '%s\n' "$cache_root/driver/$DRIVER_PINNED_SHORT/$lib"
}

DBT="$(resolve_dbt)"
DBT_S2_DRIVER="$(resolve_driver)"

die() { echo "fixture-warehouse: $*" >&2; exit 2; }

client() { # client <user> [client options...] < statements; the password travels as MYSQL_PWD
  local user="$1"; shift
  if [ -n "$SINGLESTORE_CONTAINER" ]; then
    docker exec -i -e MYSQL_PWD "$SINGLESTORE_CONTAINER" singlestore -u"$user" "$@" \
      2> >(grep -v -e getopt -e 'Using a password' >&2)
  else
    "${SINGLESTORE_CLIENT:-singlestore}" -h"$SINGLESTORE_HOST" -P"$SINGLESTORE_PORT" -u"$user" "$@" \
      2> >(grep -v -e getopt -e 'Using a password' >&2)
  fi
}
admin_sql() {
  [ -n "${SINGLESTORE_ADMIN_PASSWORD:-}" ] || die "set SINGLESTORE_ADMIN_PASSWORD"
  MYSQL_PWD="$SINGLESTORE_ADMIN_PASSWORD" client "$SINGLESTORE_ADMIN_USER" "$@"
}
user_password() { # user_password <user>: prints nothing, sets $password
  local file="$state/$1.env"
  if [ ! -s "$file" ] && [ -n "${DBT_S2_LIVE_ENV:-}" ] && [ -s "${DBT_S2_LIVE_ENV:-}" ]; then
    file="$DBT_S2_LIVE_ENV"
  fi
  [ -s "$file" ] || die "no credentials for $1 ($file); run: fixture-warehouse.sh up"
  password="$(sed -n 's/^SINGLESTORE_PASS=//p' "$file")"
}
user_sql() { # user_sql <user> [client options...] < statements
  local user="$1" password; shift
  user_password "$user"
  MYSQL_PWD="$password" client "$user" "$@"
}

recorded() { [ -f "$record" ] && grep -qxF "$1 $2" "$record"; }
remember() { recorded "$1" "$2" || echo "$1 $2" >> "$record"; }
database_exists() { [ "$(echo "select count(*) from information_schema.schemata where schema_name = '$1'" | admin_sql -N)" != 0 ]; }
user_exists() { [ "$(echo "select count(*) from information_schema.users where user = '$1'" | admin_sql -N)" != 0 ]; }

refuse_foreign() { # refuse_foreign <kind> <name>: it exists and this script did not create it
  if "${1}_exists" "$2" && ! recorded "$1" "$2"; then
    die "$1 $2 already exists and was not created by this script; nothing was changed"
  fi
}

create_user() { # create_user <name> <grant statements...>
  local name="$1" file="$state/$1.env"; shift
  if user_exists "$name" && [ ! -s "$file" ]; then
    echo "drop user '$name'@'%'" | admin_sql
  fi
  if ! user_exists "$name"; then
    (umask 077; printf 'SINGLESTORE_USER=%s\nSINGLESTORE_PASS=%s\n' "$name" "$(openssl rand -hex 24)" > "$file")
    local password; user_password "$name"
    printf "create user '%s'@'%%' identified by '%s';\n" "$name" "$password" | admin_sql
    remember user "$name"
  fi
  printf '%s;\n' "$@" | admin_sql
}

build_models() { # the live_shop models, as $dev_user builds them with the dbt fork
  [ -n "$DBT" ] && [ -x "$DBT" ] || die "no executable dbt found: run scripts/build-dbt.sh (it prints the export DBT=... line) or set DBT"
  local password work log
  user_password "$dev_user"
  work="$(mktemp -d -t dbt-s2-live-shop.XXXXXX)"
  log="$work/dbt.log"
  cp -r "$shop" "$work/project"
  if ! env -u SINGLESTORE_ADMIN_PASSWORD -u MYSQL_PWD DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true \
      SINGLESTORE_HOST="$SINGLESTORE_HOST" SINGLESTORE_PORT="$SINGLESTORE_PORT" \
      SINGLESTORE_USER="$dev_user" SINGLESTORE_PASS="$password" SINGLESTORE_DB="$fixture_db" \
      "$DBT" run --project-dir "$work/project" --profiles-dir "$work/project" --target run \
      --full-refresh --exclude "$unbuilt" --target-path "$work/target" > "$log" 2>&1; then
    grep -E 'ERROR|error\[|Finished' "$log" | sed "s/$password/<password>/g" | tail -n 10 >&2
    die "dbt run failed; its log is $log"
  fi
  grep -E 'Finished' "$log" | sed 's/^/    /' | tail -n 1
  rm -rf "$work"
}

cmd_up() {
  mkdir -p "$state"
  refuse_foreign database "$fixture_db"
  refuse_foreign database "$scale_db"
  refuse_foreign user "$dev_user"
  refuse_foreign user "$ro_user"

  echo "==> database $fixture_db"
  echo "create database if not exists $fixture_db" | admin_sql
  remember database "$fixture_db"
  local file
  for file in "$warehouse"/*.sql; do
    echo "    $(basename "$file")"
    admin_sql --default-character-set=utf8mb4 "$fixture_db" < "$file" > /dev/null
  done

  echo "==> database $scale_db ($scale_tables empty tables)"
  echo "create database if not exists $scale_db" | admin_sql
  remember database "$scale_db"
  local i
  for i in $(seq 1 "$scale_tables"); do
    printf 'create table if not exists t_%04d (id bigint not null, hk binary(16), load_ts datetime(6), src varchar(40), c05 int, c06 bigint unsigned, c07 decimal(18,4), c08 decimal(38,10), c09 double, c10 date, c11 datetime, c12 timestamp(6) null, c13 varchar(255), c14 text, c15 longtext, c16 json, c17 tinyint, c18 char(8), c19 varbinary(32), c20 bool, sort key (load_ts), shard key (id));\n' "$i"
  done | admin_sql "$scale_db"

  echo "==> users $dev_user, $ro_user"
  create_user "$dev_user" \
    "grant all on $fixture_db.* to '$dev_user'@'%'" \
    "grant select on $scale_db.* to '$dev_user'@'%'"
  create_user "$ro_user" \
    "grant select on $fixture_db.* to '$ro_user'@'%'" \
    "grant select on $scale_db.* to '$ro_user'@'%'"

  echo "==> models of $(basename "$shop") in $fixture_db (all but $unbuilt)"
  build_models
  cmd_status
}

cmd_down() {
  [ -f "$record" ] || { echo "nothing recorded in $record; nothing dropped"; return 0; }
  local kind name
  while read -r kind name; do
    case "$kind $name" in
      "database $fixture_db"|"database $scale_db")
        echo "drop database $name"
        echo "drop database if exists $name" | admin_sql ;;
      "user $dev_user"|"user $ro_user")
        echo "drop user $name"
        echo "drop user if exists '$name'@'%'" | admin_sql
        rm -f "$state/$name.env" ;;
      *) echo "left alone (not a name this script creates): $kind $name" ;;
    esac
  done < <(tac "$record")
  rm -f "$record"
}

cmd_status() {
  local kind name here mine
  for kind in database user; do
    for name in $([ "$kind" = database ] && echo "$fixture_db $scale_db" || echo "$dev_user $ro_user"); do
      "${kind}_exists" "$name" && here=exists || here=absent
      recorded "$kind" "$name" && mine="created by this script" || mine="not created by this script"
      printf '%-8s %-16s %-7s %s\n' "$kind" "$name" "$here" "$mine"
    done
  done
}

fingerprint_user() {
  if [ -s "$state/$dev_user.env" ]; then
    echo "$dev_user"
  elif [ -s "$state/$ro_user.env" ]; then
    echo "$ro_user"
  elif [ -n "${DBT_S2_LIVE_ENV:-}" ] && [ -s "${DBT_S2_LIVE_ENV:-}" ]; then
    sed -n 's/^SINGLESTORE_USER=//p' "$DBT_S2_LIVE_ENV"
  else
    echo "$ro_user"
  fi
}

cmd_fingerprint() {
  local user table; user="$(fingerprint_user)"
  user_sql "$user" -N <<EOF
select 'table', table_name, table_type from information_schema.tables
 where table_schema = '$fixture_db' order by table_name;
select 'columns', count(*), sum(crc32(concat_ws('|', table_name, column_name, ordinal_position, column_type, is_nullable)))
  from information_schema.columns where table_schema = '$fixture_db';
select 'routines', count(*) from information_schema.routines where routine_schema = '$fixture_db';
select 'scale tables', count(*) from information_schema.tables where table_schema = '$scale_db';
select 'scale columns', count(*) from information_schema.columns where table_schema = '$scale_db';
EOF
  # Row count and a checksum of every row; tables with a type to_json cannot encode get the count only.
  for table in $(echo "select table_name from information_schema.tables where table_schema = '$fixture_db' and table_type = 'BASE TABLE' order by 1" | user_sql "$user" -N); do
    echo "select 'rows', '$table', count(*), sum(crc32(to_json(t.*))) from $fixture_db.\`$table\` t" | user_sql "$user" -N 2> /dev/null \
      || echo "select 'rows', '$table', count(*), 'count only' from $fixture_db.\`$table\`" | user_sql "$user" -N
  done
}

writing_plans_since() { # statements other than reads that ran since <server time>, cluster-wide
  user_sql "$(fingerprint_user)" -N <<EOF
select lower(regexp_substr(query_text, '[A-Za-z]+')) as first_word, count(*)
  from information_schema.plancache
 where last_executed >= '$1'
   and ifnull(lower(regexp_substr(query_text, '[A-Za-z]+')), '') not in ('select', 'with', 'explain', 'profile', 'show')
 group by 1 order by 1;
EOF
}

cmd_run() {
  local as="$dev_user"
  while [ $# -gt 0 ]; do
    case "$1" in
      --as) case "$2" in dev) as="$dev_user" ;; ro) as="$ro_user" ;; *) die "--as takes dev or ro" ;; esac; shift 2 ;;
      --) shift; break ;;
      *) die "run: unknown argument $1 (usage: run [--as dev|ro] -- <command...>)" ;;
    esac
  done
  [ $# -gt 0 ] || die "run: no command given"
  [ -f "$DBT_S2_DRIVER" ] || die "no driver at $DBT_S2_DRIVER (set DBT_S2_DRIVER)"
  local password before after started status=0 writes
  if [ -n "${DBT_S2_LIVE_ENV:-}" ]; then
    [ -s "$DBT_S2_LIVE_ENV" ] || die "no credential file at $DBT_S2_LIVE_ENV"
    as="$(sed -n 's/^SINGLESTORE_USER=//p' "$DBT_S2_LIVE_ENV")"
    password="$(sed -n 's/^SINGLESTORE_PASS=//p' "$DBT_S2_LIVE_ENV")"
    [ -n "$as" ] && [ -n "$password" ] || die "$DBT_S2_LIVE_ENV must set SINGLESTORE_USER and SINGLESTORE_PASS"
  else
    user_password "$as"
  fi
  before="$(cmd_fingerprint)"
  # The plan cache keeps last_executed to the second, so the window opens at a whole second.
  started="$(echo 'select now()' | user_sql "$(fingerprint_user)" -N)"

  env -u SINGLESTORE_ADMIN_PASSWORD -u MYSQL_PWD \
    DBT_S2_LIVE_TESTS=1 SINGLESTORE_HOST="$SINGLESTORE_HOST" SINGLESTORE_PORT="$SINGLESTORE_PORT" \
    SINGLESTORE_USER="$as" SINGLESTORE_PASS="$password" SINGLESTORE_DB="$fixture_db" \
    DBT_S2_SCALE_DB="$scale_db" DBT_S2_DRIVER="$DBT_S2_DRIVER" \
    "$@" || status=$?

  after="$(cmd_fingerprint)"
  writes="$(writing_plans_since "$started")"
  if [ "$before" != "$after" ]; then
    echo "fixture-warehouse: THE FIXTURE CHANGED while the command ran:" >&2
    diff <(echo "$before") <(echo "$after") >&2 || true
    exit 1
  fi
  if [ -n "$writes" ]; then
    echo "fixture-warehouse: data-changing statements ran while the command ran (first word, plans):" >&2
    echo "$writes" >&2
    exit 1
  fi
  echo "fixture-warehouse: fixture unchanged, no data-changing statement ran (as $as)" >&2
  exit "$status"
}

cmd_workspace() {
  local dir="" as="$ro_user" password
  while [ $# -gt 0 ]; do
    case "$1" in
      --as) case "${2:-}" in dev) as="$dev_user" ;; ro) as="$ro_user" ;; *) die "--as takes dev or ro" ;; esac; shift 2 ;;
      *) dir="$1"; shift ;;
    esac
  done
  [ -n "$dir" ] || die "usage: workspace <dir> [--as dev|ro]"
  [ ! -e "$dir" ] || die "$dir exists; name a folder that does not"
  if [ -n "${DBT_S2_LIVE_ENV:-}" ]; then
    [ -s "$DBT_S2_LIVE_ENV" ] || die "no credential file at $DBT_S2_LIVE_ENV"
    as="$(sed -n 's/^SINGLESTORE_USER=//p' "$DBT_S2_LIVE_ENV")"
    password="$(sed -n 's/^SINGLESTORE_PASS=//p' "$DBT_S2_LIVE_ENV")"
    [ -n "$as" ] && [ -n "$password" ] || die "$DBT_S2_LIVE_ENV must set SINGLESTORE_USER and SINGLESTORE_PASS"
  else
    user_password "$as"
  fi
  cp -r "$shop" "$dir"
  (umask 077; printf 'SINGLESTORE_HOST=%s\nSINGLESTORE_PORT=%s\nSINGLESTORE_USER=%s\nSINGLESTORE_PASS=%s\nSINGLESTORE_DB=%s\n' \
    "$SINGLESTORE_HOST" "$SINGLESTORE_PORT" "$as" "$password" "$fixture_db" > "$dir/.env")
  echo "$dir: the live_shop project with a .env for $as (mode 600). Open it in VS Code and choose Go live."
}

case "${1:-}" in
  up) cmd_up ;;
  down) cmd_down ;;
  status) cmd_status ;;
  fingerprint) cmd_fingerprint ;;
  run) shift; cmd_run "$@" ;;
  workspace) shift; cmd_workspace "$@" ;;
  -h|--help|"") sed -n '2,39p' "$0" ;;
  *) die "unknown command: $1 (see --help)" ;;
esac
