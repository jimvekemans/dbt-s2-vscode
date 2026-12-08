-- Dialect corpus: SHOW, DESCRIBE, EXPLAIN, PROFILE, ANALYZE and OPTIMIZE.
--
-- Measured: SingleStore 10.10.0 (the local container), 2026-12-07, as user dbt_s2_dialect, which may change rows,
-- tables, views, procedures and functions of database dbt_s2_dialect and nothing else
-- Format: `--@ <id> | <verdict> | <road> | <detail>`, then the statement, up to the next `--@`.
-- Verdicts: ran; denied (for rights, after reading it); unread (denied, or refused while a
-- routine body was compiled, before the engine read all of it: its twin with `) (` added is
-- not refused as syntax); refused (after reading it); syntax
-- (refused as syntax); unsupported (refused as not supported); documented (never sent: the
-- detail gives the documentation and the reason). The detail of a refusal is the engine's
-- code and message. Roads: http (the engine's HTTP API, text as written; its connections are
-- pooled); session <name> (the entries of one session together, through the container's own
-- client); none.
-- Written by server/scripts/measure-dialect.py; the verdicts are not edited by hand.

--@ show-001 | ran | http
create table s (a int not null, b varchar(40), c double, primary key (a), shard key (a), sort key (a))

--@ show-002 | ran | http
create rowstore table r (k int not null, v text, primary key (k))

--@ show-003 | ran | http
create view v as select a, b from s

--@ show-004 | ran | http
create function f_zero() returns int as begin return 0; end

--@ show-005 | ran | http
create function f_add(x int, y int) returns int as begin return x + y; end

--@ show-169 | ran | http
create function f_term(s int) returns int as begin return s; end

--@ show-006 | ran | http
create aggregate agg_sum(int) returns int with state int initialize with f_zero iterate with f_add merge with f_add terminate with f_term

--@ show-007 | ran | http
create procedure p() as begin echo select 1; end

--@ show-008 | ran | http
insert into s values (1, 'one', 1.0), (2, 'two', 2.0)

--@ show-009 | ran | http
show tables

--@ show-010 | ran | http
show full tables

--@ show-011 | ran | http
show tables from dbt_s2_dialect

--@ show-012 | ran | http
show tables in dbt_s2_dialect like 's%'

--@ show-013 | refused | http | 1054 Unknown column 'table_type' in 'where clause'
show tables where table_type = 'BASE TABLE'

--@ show-014 | ran | http
show tables extended

--@ show-015 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
show tables from l7_elsewhere

--@ show-170 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
show tables from l7_elsewhere like

--@ show-016 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'frum dbt_s2_dialect' at line 1
show tables frum dbt_s2_dialect

--@ show-017 | ran | http
show table status

--@ show-018 | ran | http
show table status like 's'

--@ show-019 | ran | http
show columns from s

--@ show-020 | ran | http
show full columns from s

--@ show-021 | ran | http
show columns from s from dbt_s2_dialect

--@ show-022 | ran | http
show columns in s like 'a%'

--@ show-023 | ran | http
show fields from s

--@ show-024 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
show columns from missing_table

--@ show-025 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 's' at line 1
show columns s

--@ show-026 | ran | http
show index from s

--@ show-027 | ran | http
show indexes in s

--@ show-028 | ran | http
show keys from s

--@ show-029 | ran | http
show index from s where key_name = 'PRIMARY'

--@ show-030 | ran | http
show create table s

--@ show-031 | ran | http
show create table dbt_s2_dialect.s

--@ show-032 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
show create table missing_table

--@ show-033 | ran | http
show create view v

--@ show-034 | ran | http
show create procedure p

--@ show-035 | ran | http
show create function f_zero

--@ show-036 | ran | http
show create aggregate agg_sum

--@ show-037 | refused | http | 2219 Aggregate 'dbt_s2_dialect.missing_agg' doesn't exist
show create aggregate missing_agg

--@ show-038 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'dbt_s2_dialect'
show create pipeline missing_pipeline

--@ show-039 | unsupported | http | 1706 Feature 'SHOW CREATE DATABASE' is not supported by SingleStore.
show create database dbt_s2_dialect

--@ show-040 | unsupported | http | 1706 Feature 'SHOW CREATE DATABASE' is not supported by SingleStore.
show create schema dbt_s2_dialect

--@ show-041 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'user current_user' at line 1
show create user current_user

--@ show-042 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
show create

--@ show-043 | ran | http
show databases

--@ show-044 | ran | http
show schemas

--@ show-045 | ran | http
show databases like 'dbt%'

--@ show-046 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show databases extended

--@ show-047 | ran | http
show procedures

--@ show-048 | ran | http
show procedures like 'p%'

--@ show-049 | ran | http
show procedure status

--@ show-050 | ran | http
show functions

--@ show-051 | ran | http
show function status

--@ show-052 | ran | http
show aggregates

--@ show-053 | ran | http
show variables

--@ show-054 | ran | http
show variables like 'sql_mode'

--@ show-055 | ran | http
show session variables like 'max%'

--@ show-056 | ran | http
show global variables like 'max_connections'

--@ show-057 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ''version'' at line 1
show variables where variable_name = 'version'

--@ show-058 | ran | http
show status

--@ show-059 | ran | http
show global status like 'Uptime'

--@ show-060 | ran | http
show status extended

--@ show-061 | ran | http
show processlist

--@ show-062 | ran | http
show full processlist

--@ show-063 | ran | http
show warnings

--@ show-064 | ran | http
show warnings limit 5

--@ show-065 | ran | http
show errors

--@ show-066 | ran | http
show count(*) warnings

--@ show-067 | ran | http
show grants

--@ show-068 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'current_user' at line 1
show grants for current_user

--@ show-069 | denied | http | 1227 Access denied; you need (at least one of) the GRANT, SHOW_METADATA privilege(s) for this operation
show grants for 'root'@'%'

--@ show-070 | ran | http
show users

--@ show-071 | ran | http
show roles

--@ show-072 | ran | http
show charset

--@ show-073 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'like 'utf8%'' at line 1
show character set like 'utf8%'

--@ show-074 | ran | http
show collation like 'utf8mb4_bin'

--@ show-075 | ran | http
show engines

--@ show-076 | ran | http
show plugins

--@ show-077 | ran | http
show privileges

--@ show-078 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show partitions

--@ show-079 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show partitions on dbt_s2_dialect

--@ show-080 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show partitions on l7_elsewhere

--@ show-081 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show leaves

--@ show-082 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show aggregators

--@ show-083 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA privilege(s) for this operation
show cluster status

--@ show-084 | ran | http
show resource pools

--@ show-085 | ran | http
show plancache

--@ show-086 | denied | http | 1227 Access denied; you need (at least one of) the PROCESS privilege(s) for this operation
show plan 1

--@ show-087 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_LINK privilege(s) for this operation
show links

--@ show-088 | ran | http
show result tables

--@ show-089 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show columnar merge status for s

--@ show-090 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 's partitions' at line 1
show table s partitions

--@ show-091 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'dbt_s2_dialect'
show database status

--@ show-092 | denied | http | 1227 Access denied; you need (at least one of) the SHOW_METADATA, CLUSTER privilege(s) for this operation
show replication status

--@ show-093 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'master status' at line 1
show master status

--@ show-094 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'slave status' at line 1
show slave status

--@ show-095 | ran | http
show events

--@ show-096 | ran | http
show triggers

--@ show-097 | ran | http
show open tables

--@ show-098 | refused | http | 1952 Profile statistics do not exist for the plan
show profile

--@ show-099 | ran | http
show profiles

--@ show-100 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
show

--@ show-101 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'nothing_like_this' at line 1
show nothing_like_this

--@ show-102 | ran | http
describe s

--@ show-103 | ran | http
desc s

--@ show-104 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'a' at line 1
describe s a

--@ show-105 | ran | http
describe dbt_s2_dialect.s

--@ show-106 | ran | http
explain s

--@ show-107 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
describe missing_table

--@ show-108 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
describe

--@ show-109 | ran | http
explain select a from s where a = 1

--@ show-110 | ran | http
explain extended select a from s

--@ show-111 | ran | http
explain json select a from s

--@ show-112 | ran | http
explain mpl select a from s

--@ show-113 | ran | http
explain mbc select a from s

--@ show-114 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '=json select a from s' at line 1
explain format=json select a from s

--@ show-115 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'analyze select a from s' at line 1
explain analyze select a from s

--@ show-116 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'values (9, 'nine', 9)' at line 1
explain insert into s values (9, 'nine', 9)

--@ show-117 | ran | http
explain update s set b = 'x' where a = 1

--@ show-118 | ran | http
explain delete from s where a = 9

--@ show-119 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'from s' at line 1
explain select from s

--@ show-120 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
explain

--@ show-121 | ran | http
profile select a from s where a = 1

--@ show-122 | ran | http
profile select s.a, r.v from s join r on r.k = s.a

--@ show-123 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'values (8, 'eight', 8)' at line 1
profile insert into s values (8, 'eight', 8)

--@ show-124 | ran | http
profile update s set c = c + 1 where a = 8

--@ show-125 | ran | http
profile delete from s where a = 8

--@ show-126 | ran | http
profile with x as (select a from s) select * from x

--@ show-127 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'from s' at line 1
profile select from s

--@ show-128 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
profile

--@ show-129 | ran | http
show profile json

--@ show-130 | ran | http
show profile ui

--@ show-131 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
show profile process

--@ show-132 | ran | http
analyze table s

--@ show-133 | ran | http
analyze table s columns a, b enable

--@ show-134 | ran | http
analyze table s columns all enable

--@ show-135 | refused | http | 2245 Cannot disable histograms on a table when running with autostats_histogram_mode=create.
analyze table s columns c disable

--@ show-136 | refused | http | 2245 Cannot disable histograms on a table when running with autostats_histogram_mode=create.
analyze table s columns all disable

--@ show-137 | ran | http
analyze table s drop

--@ show-138 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
analyze table s columns

--@ show-139 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ', r' at line 1
analyze table s, r

--@ show-140 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
analyze table missing_table

--@ show-141 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 's' at line 1
analyze s

--@ show-142 | ran | http
optimize table s

--@ show-143 | ran | http
optimize table s full

--@ show-144 | ran | http
optimize table s flush

--@ show-145 | ran | http
optimize table s fix_alter

--@ show-146 | ran | http
optimize table s index

--@ show-147 | refused | http | 2587 Leaf Error (127.0.0.1:3307): 'WARM BLOB CACHE' is only supported on unlimited storage databases.
optimize table s warm blob cache for column b

--@ show-148 | ran | http
optimize table r

--@ show-149 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'partial' at line 1
optimize table s partial

--@ show-150 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
optimize table missing_table

--@ show-151 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 's' at line 1
optimize s

--@ show-152 | ran | http
check table s

--@ show-153 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'repair table s' at line 1
repair table s

--@ show-154 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'checksum table s' at line 1
checksum table s

--@ show-155 | ran | http
select * from information_schema.routines where routine_schema = 'dbt_s2_dialect'

--@ show-156 | ran | http
select * from information_schema.parameters where specific_schema = 'dbt_s2_dialect'

--@ show-157 | ran | http
select * from information_schema.statistics where table_schema = 'dbt_s2_dialect'

--@ show-158 | ran | http
select * from information_schema.table_statistics where database_name = 'dbt_s2_dialect'

--@ show-159 | ran | http
select * from information_schema.views where table_schema = 'dbt_s2_dialect'

--@ show-160 | denied | http | 1227 Access denied; you need (at least one of) the PROCESS privilege(s) for this operation
select * from information_schema.mv_queries limit 1

--@ show-161 | refused | http | 1146 Table 'information_schema.no_such_view' doesn't exist
select * from information_schema.no_such_view

--@ show-162 | ran | http
drop aggregate agg_sum

--@ show-163 | ran | http
drop function f_zero

--@ show-164 | ran | http
drop function f_add

--@ show-165 | ran | http
drop procedure p

--@ show-166 | ran | http
drop view v

--@ show-167 | ran | http
drop table r

--@ show-168 | ran | http
drop table s
