-- Dialect corpus: inserts, updates, deletes and loads.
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

--@ dml-001 | ran | http
create table s (a int not null, b varchar(40), c double default 0, d date, primary key (a), shard key (a))

--@ dml-002 | ran | http
create table t (id bigint not null auto_increment, s_a int, name text, amount decimal(12,2), j json, primary key (id), shard key (id))

--@ dml-003 | ran | http
create rowstore table r (k int not null, v text, n int default 0, primary key (k))

--@ dml-004 | ran | http
create reference table codes (code char(2) not null, label varchar(40), primary key (code))

--@ dml-005 | ran | http
insert into s values (1, 'one', 1.5, '2026-01-01')

--@ dml-006 | ran | http
insert into s (a, b) values (2, 'two'), (3, 'three')

--@ dml-007 | ran | http
insert s values (4, 'four', 4.5, null)

--@ dml-008 | ran | http
insert into s set a = 5, b = 'five'

--@ dml-009 | ran | http
insert into s (a, b, c) values (6, 'six', default)

--@ dml-010 | ran | http
insert into s values (7, 'seven', default, default)

--@ dml-011 | ran | http
insert ignore into s values (1, 'dup', 0, null)

--@ dml-012 | ran | http
insert into s values (1, 'one again', 1, null) on duplicate key update b = values(b), c = c + 1

--@ dml-013 | ran | http
insert into s (a, b) values (2, 'x') on duplicate key update b = 'y'

--@ dml-014 | ran | http
insert into s (a, b) select k + 100, v from r

--@ dml-015 | ran | http
insert into s (a, b) select k + 200, v from r on duplicate key update b = 'z'

--@ dml-016 | ran | http
insert into s select k + 300, v, 0, null from r where k > 0

--@ dml-017 | ran | http
insert into s (a, b) (select k + 400, v from r)

--@ dml-018 | ran | http
insert into s (a, b) with x as (select k + 500 as k, v from r) select k, v from x

--@ dml-019 | ran | http
insert into r values (1, 'x', 1), (2, 'y', 2)

--@ dml-020 | ran | http
insert into r values (1, 'x2', 1) on duplicate key delete when v = 'x' else update v = 'x2'

--@ dml-021 | ran | http
insert into t (s_a, name, amount, j) values (1, 'alpha', 10.5, '{"k":1}')

--@ dml-022 | ran | http
insert into t (s_a, name) values (2, 'beta')

--@ dml-023 | ran | http
insert into codes values ('BE', 'Belgium'), ('NL', 'Netherlands'), ('LU', 'Luxembourg')

--@ dml-024 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'returning a' at line 1
insert into s values (8, 'eight', 8.0, '2026-01-01') returning a

--@ dml-025 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'partition (p0) values (9, 'nine', 9, null)' at line 1
insert into s partition (p0) values (9, 'nine', 9, null)

--@ dml-026 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
insert into s values

--@ dml-027 | refused | http | 1136 Column count doesn't match value count at row 1
insert into s (a, b) values (10)

--@ dml-028 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'update b = 'y'' at line 1
insert into s values (11, 'x', 0, null) on duplicate update b = 'y'

--@ dml-029 | ran | http
insert into s value (12, 'twelve', 0, null)

--@ dml-030 | ran | http
insert into s set a = 13, b = 'x' on duplicate key update b = 'y'

--@ dml-031 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
insert into missing_table values (1)

--@ dml-032 | refused | http | 1054 Unknown column 'missing_column' in 'field list'
insert into s (missing_column) values (1)

--@ dml-033 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
insert into l7_elsewhere.s values (1)

--@ dml-034 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
insert into l7_elsewhere.s values (1

--@ dml-035 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'delayed into s values (14, 'x', 0, null)' at line 1
insert delayed into s values (14, 'x', 0, null)

--@ dml-036 | ran | http
insert low_priority into s values (15, 'x', 0, null)

--@ dml-037 | ran | http
insert high_priority into s values (16, 'x', 0, null)

--@ dml-038 | ran | http
replace into s values (1, 'one replaced', 1, null)

--@ dml-039 | ran | http
replace into s (a, b) values (17, 'seventeen')

--@ dml-040 | ran | http
replace into s (a, b) select k + 600, v from r

--@ dml-041 | ran | http
replace s set a = 18, b = 'eighteen'

--@ dml-042 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'on duplicate key update b = 'y'' at line 1
replace into s values (19, 'x', 0, null) on duplicate key update b = 'y'

--@ dml-043 | ran | http
update s set b = 'uno' where a = 1

--@ dml-044 | ran | http
update s set b = upper(b), c = c * 2 where a in (2, 3)

--@ dml-045 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'default where a = 4' at line 1
update s set c = default where a = 4

--@ dml-046 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'order by a desc limit 1' at line 1
update s set b = 'last' order by a desc limit 1

--@ dml-047 | unsupported | http | 1749 Feature 'UPDATE...LIMIT must be constrained to a single partition' is not supported by SingleStore Distributed.
update s set b = 'first' limit 1

--@ dml-048 | ran | http
update r set v = 'q' where k = 1

--@ dml-049 | ran | http
update s join r on r.k = s.a set s.b = r.v

--@ dml-050 | ran | http
update s, r set s.b = r.v where r.k = s.a

--@ dml-051 | ran | http
update s set b = (select max(v) from r) where a = 1

--@ dml-052 | ran | http
update s inner join t on t.s_a = s.a set s.c = t.amount where t.amount is not null

--@ dml-053 | ran | http
update t set j = json_set_double(j, 'k', 2) where id > 0

--@ dml-054 | ran | http
update t set j::k = 3 where id > 0

--@ dml-055 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'ignore s set a = 1 where a = 2' at line 1
update ignore s set a = 1 where a = 2

--@ dml-056 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'low_priority s set b = b' at line 1
update low_priority s set b = b

--@ dml-057 | ran | http
update s as x set x.b = 'alias' where x.a = 1

--@ dml-058 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'from r where r.k = s.a' at line 1
update s set b = 'x' from r where r.k = s.a

--@ dml-059 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'where a = 1' at line 1
update s set where a = 1

--@ dml-060 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '= 'x'' at line 1
update s b = 'x'

--@ dml-061 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
update s set b = 'x' where

--@ dml-062 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
update missing_table set b = 1

--@ dml-063 | refused | http | 1054 Unknown column 'missing_column' in 'field list'
update s set missing_column = 1

--@ dml-064 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
update l7_elsewhere.s set b = 1

--@ dml-065 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
update l7_elsewhere.s set b =

--@ dml-066 | ran | http
delete from s where a = 19

--@ dml-067 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'order by a limit 1' at line 1
delete from s where a > 600 order by a limit 1

--@ dml-068 | ran | http
delete from s where a > 500 limit 2

--@ dml-069 | ran | http
delete s from s join r on r.k + 600 = s.a

--@ dml-070 | ran | http
delete s from s, r where r.k + 100 = s.a

--@ dml-071 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'using s join r on r.k + 200 = s.a' at line 1
delete from s using s join r on r.k + 200 = s.a

--@ dml-072 | refused | http | 1716 Operation 'Delete from Multiple Tables' is not allowed.
delete s, r from s join r on r.k = s.a where s.a = -1

--@ dml-073 | ran | http
delete from s where a in (select k + 300 from r)

--@ dml-074 | ran | http
delete from s where exists (select 1 from r where r.k + 400 = s.a)

--@ dml-075 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'ignore from s where a = -1' at line 1
delete ignore from s where a = -1

--@ dml-076 | refused | http | 1051 Unknown table 'quick'
delete quick from s where a = -1

--@ dml-077 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'low_priority from s where a = -1' at line 1
delete low_priority from s where a = -1

--@ dml-078 | ran | http
delete x from s as x where x.a = -1

--@ dml-079 | ran | http
delete from s as x where x.a = -1

--@ dml-080 | ran | http
delete from s returning a

--@ dml-081 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'where a = -1' at line 1
delete s where a = -1

--@ dml-082 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'where a = 1' at line 1
delete from where a = 1

--@ dml-083 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
delete from s where

--@ dml-084 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
delete from missing_table

--@ dml-085 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
delete from l7_elsewhere.s

--@ dml-086 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
delete from l7_elsewhere.s where

--@ dml-087 | ran | http
truncate table r

--@ dml-088 | ran | http
truncate codes

--@ dml-089 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
truncate table missing_table

--@ dml-090 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
truncate table

--@ dml-091 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data infile '/tmp/dbt_s2_dialect_none/s.csv' into table s

--@ dml-092 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.csv' into table s fields terminated by ',' enclosed by '"' lines terminated by '\n' ignore 1 lines (a, b, @c) set c = @c * 2

--@ dml-093 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.csv' replace into table s columns terminated by '\t' (a, b)

--@ dml-094 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.csv' skip duplicate key errors into table s

--@ dml-095 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.json' into table t format json (s_a <- k, name <- n default 'x')

--@ dml-096 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.avro' into table t format avro (s_a <- %::k)

--@ dml-097 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.csv' into table s errors handle 'bad-rows'

--@ dml-098 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data local infile '/tmp/dbt_s2_dialect_none/s.csv' skip constraint errors into table s max_errors 10

--@ dml-099 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a place outside the container
load data s3 'bucket/s.csv' config '{"region":"us-east-1"}' credentials '{}' into table s

--@ dml-100 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/load-data/ | names a file
load data infile '/tmp/dbt_s2_dialect_none/s.csv' into table s fields terminated by ',' optionally enclosed by '"' escaped by '\\' lines starting by '>' terminated by '\n'

--@ dml-101 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'into table s' at line 1
load data into table s

--@ dml-102 | ran | http
drop table codes
