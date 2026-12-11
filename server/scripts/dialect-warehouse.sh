#!/usr/bin/env bash
# The scratch database of the dialect corpus: one database, and one user that may work only
# in it, in the local SingleStore container.
#
# Usage: server/scripts/dialect-warehouse.sh <command>
#   up        create the database and the user; refuses when a name exists that it did not create
#   down      drop exactly what `up` created, and nothing else
#   status    what exists, whether this script created it, and whether sending is paused
#   pause     stop `sql` and `run` from now on, and wait until none is running
#   resume    let them work again
#   sql [client options...] < statements
#             send statements as the scratch user, in the scratch database, through the
#             container's own client
#   run -- <command...>
#             run a command with the scratch user's connection in its environment
#
# Creates: database dbt_s2_dialect and user dbt_s2_dialect. The user may read and change rows
# and create, alter and drop tables, views, procedures and functions in that database. It has
# no right to pipelines, files, links, connections out, other databases or anything
# cluster-wide. The random password is kept in $env_file (default
# ${DBT_S2_LIVE_STATE:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2/live}/dbt_s2_dialect.env,
# mode 600) and never printed.
#
# `sql` and `run` work only while $state/dialect-sending holds the word `open`
# (`resume` writes it, `pause` writes `paused`): the live tests of fixture-warehouse.sh fail
# when a data-changing statement runs anywhere meanwhile. Both hold
# $state/dialect.lock while they work, and `pause` waits for that lock.
#
# Env: SINGLESTORE_ADMIN_PASSWORD (up, down and status), SINGLESTORE_ADMIN_USER (root),
#      SINGLESTORE_HOST (127.0.0.1), SINGLESTORE_PORT (3306), SINGLESTORE_HTTP_PORT (9000),
#      SINGLESTORE_CONTAINER (singlestore; empty uses SINGLESTORE_CLIENT directly),
#      DBT_S2_CACHE / DBT_S2_LIVE_STATE / DBT_S2_DIALECT_ENV / DBT_S2_DIALECT_DB.
# `run` sets for the command: SINGLESTORE_HOST, SINGLESTORE_PORT, SINGLESTORE_HTTP_PORT,
#      SINGLESTORE_USER, SINGLESTORE_PASS, SINGLESTORE_DB. The admin password is not passed on.
set -euo pipefail

cache_root="${DBT_S2_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2}"
state="${DBT_S2_LIVE_STATE:-$cache_root/live}"
record="$state/dialect-created.txt"
sending="$state/dialect-sending"
lock="$state/dialect.lock"
name="${DBT_S2_DIALECT_DB:-dbt_s2_dialect}" # the database and the user
env_file="${DBT_S2_DIALECT_ENV:-$state/$name.env}"

: "${SINGLESTORE_HOST:=127.0.0.1}" "${SINGLESTORE_PORT:=3306}" "${SINGLESTORE_HTTP_PORT:=9000}"
: "${SINGLESTORE_ADMIN_USER:=root}"
SINGLESTORE_CONTAINER="${SINGLESTORE_CONTAINER-singlestore}"

die() { echo "dialect-warehouse: $*" >&2; exit 2; }

client() { # client <user> [client options...] < statements; the password travels as MYSQL_PWD
  local user="$1" status=0; shift
  if [ -n "$SINGLESTORE_CONTAINER" ]; then
    { docker exec -i -e MYSQL_PWD "$SINGLESTORE_CONTAINER" singlestore -u"$user" "$@" 2>&1 1>&3 3>&- \
        | { grep -v -e getopt -e 'Using a password' >&2 || true; }; } 3>&1 || status=$?
  else
    { "${SINGLESTORE_CLIENT:-singlestore}" -h"$SINGLESTORE_HOST" -P"$SINGLESTORE_PORT" -u"$user" "$@" 2>&1 1>&3 3>&- \
        | { grep -v -e getopt -e 'Using a password' >&2 || true; }; } 3>&1 || status=$?
  fi
  return "$status"
}
admin_sql() {
  [ -n "${SINGLESTORE_ADMIN_PASSWORD:-}" ] || die "set SINGLESTORE_ADMIN_PASSWORD"
  MYSQL_PWD="$SINGLESTORE_ADMIN_PASSWORD" client "$SINGLESTORE_ADMIN_USER" "$@"
}
scratch_password() { # prints nothing, sets $password
  [ -s "$env_file" ] || die "the scratch database is not up yet (no $env_file)"
  password="$(sed -n 's/^SINGLESTORE_PASS=//p' "$env_file")"
}

recorded() { [ -f "$record" ] && grep -qxF "$1 $name" "$record"; }
remember() { recorded "$1" || echo "$1 $name" >> "$record"; }
database_exists() { [ "$(echo "select count(*) from information_schema.schemata where schema_name = '$name'" | admin_sql -N)" != 0 ]; }
user_exists() { [ "$(echo "select count(*) from information_schema.users where user = '$name'" | admin_sql -N)" != 0 ]; }

cmd_up() {
  mkdir -p "$state"
  local kind password
  for kind in database user; do
    if "${kind}_exists" && ! recorded "$kind"; then
      die "$kind $name already exists and was not created by this script; nothing was changed"
    fi
  done
  echo "create database if not exists $name partitions 2" | admin_sql
  remember database
  if user_exists && [ ! -s "$env_file" ]; then
    echo "drop user '$name'@'%'" | admin_sql
  fi
  if ! user_exists; then
    (umask 077; printf 'SINGLESTORE_USER=%s\nSINGLESTORE_PASS=%s\n' "$name" "$(openssl rand -hex 24)" > "$env_file")
    scratch_password
    printf "create user '%s'@'%%' identified by '%s';\n" "$name" "$password" | admin_sql
    remember user
  fi
  admin_sql <<SQL
grant select, insert, update, delete, create, drop, alter, index on $name.* to '$name'@'%';
grant create view, show view, alter view, drop view on $name.* to '$name'@'%';
grant create routine, alter routine, execute on $name.* to '$name'@'%';
grant create temporary tables, lock tables on $name.* to '$name'@'%';
SQL
  cmd_status
}

cmd_down() {
  [ -f "$record" ] || { echo "nothing recorded in $record; nothing dropped"; return 0; }
  exec 9> "$lock"
  flock 9
  if recorded database; then
    echo "drop database $name"
    echo "drop database if exists $name" | admin_sql
  fi
  if recorded user; then
    echo "drop user $name"
    echo "drop user if exists '$name'@'%'" | admin_sql
    rm -f "$env_file"
  fi
  rm -f "$record"
}

cmd_status() {
  local kind here mine
  for kind in database user; do
    if "${kind}_exists"; then here=exists; else here=absent; fi
    if recorded "$kind"; then mine="created by this script"; else mine="not created by this script"; fi
    printf '%-8s %-16s %-7s %s\n' "$kind" "$name" "$here" "$mine"
  done
  if sending_is_open; then echo "sending is open"; else echo "sending is paused ($sending does not say open)"; fi
}

sending_is_open() { [ "$(cat "$sending" 2> /dev/null)" = open ]; }
cmd_pause() {
  mkdir -p "$state"
  echo paused > "$sending"
  exec 9> "$lock"
  flock 9
  echo "sending is paused and none is running"
}
cmd_resume() {
  mkdir -p "$state"
  echo open > "$sending"
  echo "sending is open"
}
refuse_while_paused() {
  if ! sending_is_open; then
    die "sending is paused for now: other tests on this engine must not see a data-changing statement. Try again later; do not change $sending"
  fi
}
hold() { # the lock stays with this script, and with what it starts, until they end
  refuse_while_paused
  exec 9> "$lock"
  flock 9
  refuse_while_paused
}

cmd_sql() {
  local password
  scratch_password
  hold
  MYSQL_PWD="$password" client "$name" --database="$name" "$@"
}

cmd_run() {
  if [ "${1:-}" = "--" ]; then shift; fi
  [ $# -gt 0 ] || die "run: no command given (usage: run -- <command...>)"
  local password
  scratch_password
  hold
  env -u SINGLESTORE_ADMIN_PASSWORD -u MYSQL_PWD \
    SINGLESTORE_HOST="$SINGLESTORE_HOST" SINGLESTORE_PORT="$SINGLESTORE_PORT" \
    SINGLESTORE_HTTP_PORT="$SINGLESTORE_HTTP_PORT" SINGLESTORE_USER="$name" \
    SINGLESTORE_PASS="$password" SINGLESTORE_DB="$name" "$@"
}

case "${1:-}" in
  up) cmd_up ;;
  down) cmd_down ;;
  status) cmd_status ;;
  pause) cmd_pause ;;
  resume) cmd_resume ;;
  sql) shift; cmd_sql "$@" ;;
  run) shift; cmd_run "$@" ;;
  *) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 2 ;;
esac
