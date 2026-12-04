#!/usr/bin/env bash
# Prints DDL for empty synthetic tables t_<from>..t_<to> (20 columns each) in dbt_s2_scale.
# Usage: make_scale.sh <from> <to> | <the container's own SQL client>
set -euo pipefail
from=${1:?first table number}
to=${2:?last table number}

echo "create database if not exists dbt_s2_scale;"
echo "use dbt_s2_scale;"
for i in $(seq "$from" "$to"); do
  printf 'create table if not exists t_%04d (id bigint not null, hk binary(16), load_ts datetime(6), src varchar(40), c05 int, c06 bigint unsigned, c07 decimal(18,4), c08 decimal(38,10), c09 double, c10 date, c11 datetime, c12 timestamp(6) null, c13 varchar(255), c14 text, c15 longtext, c16 json, c17 tinyint, c18 char(8), c19 varbinary(32), c20 bool, sort key (load_ts), shard key (id));\n' "$i"
done
