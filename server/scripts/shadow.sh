#!/usr/bin/env bash
# A schema-only shadow of a real dbt project in the local SingleStore container: its databases
# with empty tables, so live features can be checked at real size without any data.
#
# Usage: server/scripts/shadow.sh <command>
#   up <dir>   create the databases and tables described in <dir>; refuses, before changing
#              anything, when one of the databases already exists
#   down       drop exactly the databases `up` created, and nothing else
#   status     how many databases and tables of the shadow exist
#
# <dir> is written by `dbt-s2 corpus --shadow-ddl <dir>`:
#   databases.txt   one database name per line
#   sources.sql     source tables; models.sql: model tables in dependency order
# Both .sql files start with the line `delimiter //s2-shadow//` and end every statement with a
# line `//s2-shadow//`. Every statement starts with
#   create table if not exists `<database>`.`<table>`
# for a database of databases.txt; `up` checks that before it changes anything.
#
# Names of the project never reach the terminal: this script prints counts only. The
# client's own messages go to <cache>/shadow/apply.log (mode 600), which stays on this machine.
#
# Env: SINGLESTORE_ADMIN_PASSWORD (required), SINGLESTORE_ADMIN_USER (root),
#      SINGLESTORE_CONTAINER (singlestore; empty uses SINGLESTORE_CLIENT directly),
#      DBT_S2_CACHE / DBT_S2_SHADOW_STATE,
#      DBT_S2_SHADOW_READERS ("dbt_s2_ro dbt_s2_dev"): users that may select from the shadow.
set -euo pipefail

cache_root="${DBT_S2_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2}"
state="${DBT_S2_SHADOW_STATE:-$cache_root/shadow}"
record="$state/created.txt"
log="$state/apply.log"
delimiter='//s2-shadow//'
reserved=" information_schema memsql cluster dbt_s2_fixture dbt_s2_scale "
: "${SINGLESTORE_ADMIN_USER:=root}" "${DBT_S2_SHADOW_READERS:=dbt_s2_ro dbt_s2_dev}"
SINGLESTORE_CONTAINER="${SINGLESTORE_CONTAINER-singlestore}"

die() { echo "shadow: $*" >&2; exit 2; }

admin_sql() { # admin_sql [client options...] < statements; the password travels as MYSQL_PWD
  [ -n "${SINGLESTORE_ADMIN_PASSWORD:-}" ] || die "set SINGLESTORE_ADMIN_PASSWORD"
  if [ -n "$SINGLESTORE_CONTAINER" ]; then
    MYSQL_PWD="$SINGLESTORE_ADMIN_PASSWORD" docker exec -i -e MYSQL_PWD "$SINGLESTORE_CONTAINER" \
      singlestore -u"$SINGLESTORE_ADMIN_USER" "$@" 2> >(grep -v -e getopt -e 'Using a password' >&2)
  else
    MYSQL_PWD="$SINGLESTORE_ADMIN_PASSWORD" "${SINGLESTORE_CLIENT:-singlestore}" \
      -h"${SINGLESTORE_HOST:-127.0.0.1}" -P"${SINGLESTORE_PORT:-3306}" -u"$SINGLESTORE_ADMIN_USER" "$@" \
      2> >(grep -v -e getopt -e 'Using a password' >&2)
  fi
}
count() { echo "$1" | admin_sql -N; }
quoted_list() { sed "s/.*/'&'/" "$1" | paste -sd, -; }
database_exists() { [ "$(count "select count(*) from information_schema.schemata where schema_name = '$1'")" != 0 ]; }
user_exists() { [ "$(count "select count(*) from information_schema.users where user = '$1'")" != 0 ]; }

check_names() { # every name is a plain identifier and none is a database of the server or the fixture
  local name
  [ -s "$1" ] || die "no databases listed in $1"
  while read -r name; do
    [[ "$name" =~ ^[A-Za-z0-9_]+$ ]] || die "a database name in $1 is not a plain identifier"
    [[ "$reserved" != *" ${name,,} "* ]] || die "$1 lists a database this script never touches"
  done < "$1"
}

check_statements() { # check_statements <databases.txt> <file.sql>: only tables in the listed databases
  local names; names="$(paste -sd'|' "$1")"
  [ "$(head -n 1 "$2")" = "delimiter $delimiter" ] || die "$(basename "$2") does not start with: delimiter $delimiter"
  awk -v delimiter="$delimiter" -v names="^create table if not exists \`($names)\`[.]\`[^\`]+\`" '
    NR == 1 { expect = 1; next }
    $0 == delimiter { expect = 1; statements++; next }
    expect && $0 ~ /^[[:space:]]*$/ { next }
    expect { if (tolower($0) !~ tolower(names)) bad++; expect = 0 }
    END { print statements + 0, bad + 0 }' "$2"
}

apply() { # apply <file.sql>: every statement, going on after one fails; prints the failures per error number
  local file="$1" failures
  echo "-- $(basename "$file") $(date '+%F %T')" >> "$log"
  admin_sql --force --default-character-set=utf8mb4 < "$file" > /dev/null 2>> "$log" || true
  failures="$(sed -n "/^-- $(basename "$file") /,\$p" "$log" | { grep -o '^ERROR [0-9]*' || true; } | sort | uniq -c | awk '{printf "%s%s × %s", sep, $3, $1; sep = ", "}')"
  echo "    statements refused, by SingleStore error number: ${failures:-none}"
}

cmd_up() {
  local dir="${1:-}" name statements bad file reader
  [ -d "$dir" ] || die "usage: shadow.sh up <dir written by dbt-s2 corpus --shadow-ddl>"
  [ ! -s "$record" ] || die "a shadow is already up ($(wc -l < "$record") databases); run: shadow.sh down"
  check_names "$dir/databases.txt"
  for file in sources.sql models.sql; do
    [ -f "$dir/$file" ] || die "$dir/$file is missing"
    read -r statements bad < <(check_statements "$dir/databases.txt" "$dir/$file")
    [ "$bad" = 0 ] || die "$file: $bad of $statements statements do not create a table in a listed database; nothing was changed"
    echo "==> $file: $statements statements, all create tables in the listed databases"
  done
  while read -r name; do
    ! database_exists "$name" || die "a database of this project already exists in the container; nothing was changed"
  done < "$dir/databases.txt"

  mkdir -p "$state"; (umask 077; : > "$log")
  echo "==> $(wc -l < "$dir/databases.txt") databases"
  while read -r name; do
    echo "create database \`$name\`" | admin_sql
    echo "$name" >> "$record"
  done < "$dir/databases.txt"

  echo "==> source tables"; apply "$dir/sources.sql"
  echo "==> model tables";  apply "$dir/models.sql"

  for reader in $DBT_S2_SHADOW_READERS; do
    user_exists "$reader" || { echo "    no user $reader: no grant"; continue; }
    while read -r name; do echo "grant select on \`$name\`.* to '$reader'@'%';"; done < "$record" | admin_sql
  done
  cmd_status
}

cmd_down() {
  [ -s "$record" ] || { echo "nothing recorded in $record; nothing dropped"; return 0; }
  local name reader dropped=0
  while read -r name; do
    [[ "$name" =~ ^[A-Za-z0-9_]+$ ]] && [[ "$reserved" != *" ${name,,} "* ]] || die "the record holds a name this script never drops"
    for reader in $DBT_S2_SHADOW_READERS; do
      user_exists "$reader" && echo "revoke select on \`$name\`.* from '$reader'@'%'" | admin_sql 2> /dev/null || true
    done
    echo "drop database if exists \`$name\`" | admin_sql
    dropped=$((dropped + 1))
  done < <(tac "$record")
  rm -f "$record"
  echo "dropped $dropped databases"
}

cmd_status() {
  [ -s "$record" ] || { echo "no shadow is up"; return 0; }
  local names; names="$(quoted_list "$record")"
  echo "databases recorded: $(wc -l < "$record"), existing: $(count "select count(*) from information_schema.schemata where schema_name in ($names)")"
  echo "tables: $(count "select count(*) from information_schema.tables where table_schema in ($names)")"
  echo "  with SingleStore's own column types: $(count "select count(*) from information_schema.tables where table_schema in ($names) and table_comment = ''")"
  echo "  source tables:                       $(count "select count(*) from information_schema.tables where table_schema in ($names) and table_comment = 's2-shadow source'")"
  echo "  from inferred columns (fallback):    $(count "select count(*) from information_schema.tables where table_schema in ($names) and table_comment = 's2-shadow inferred'")"
}

case "${1:-}" in
  up) shift; cmd_up "$@" ;;
  down) cmd_down ;;
  status) cmd_status ;;
  -h|--help|"") sed -n '2,24p' "$0" ;;
  *) die "unknown command: $1 (see --help)" ;;
esac
