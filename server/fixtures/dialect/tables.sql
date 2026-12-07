-- Dialect corpus: databases, tables, indexes and views.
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

--@ table-001 | ran | http
create table plain (a int, b text)

--@ table-194 | ran | http
create table words (year int, month int, rank int, status text, type text, value int, comment text, user text)

--@ table-195 | ran | http
select year, month, rank, status, type, value, comment, user from words

--@ table-196 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'int)' at line 1
create table bad_key (key int)

--@ table-002 | ran | http
create table if not exists plain (a int, b text)

--@ table-003 | refused | http | 1050 Table 'plain' already exists
create table plain (a int)

--@ table-004 | ran | http
create table keyed (id bigint not null, name varchar(100) not null default '', primary key (id))

--@ table-005 | ran | http
create table inline_pk (id int primary key, name text)

--@ table-006 | ran | http
create table sharded (id bigint not null, other int, shard key (id), sort key (other))

--@ table-007 | ran | http
create table sharded_named (id bigint not null, other int, shard key id_shard (id), sort key (other desc))

--@ table-008 | ran | http
create table empty_shard (id int, shard key ())

--@ table-009 | ran | http
create table sort_two (a int, b datetime, sort key (b, a))

--@ table-010 | unsupported | http | 1706 Feature 'multiple UNIQUE indexes with at least one index containing multiple columns on columnstore table' is not supported by SingleStore.
create table unique_key (id int not null, code varchar(10) not null, primary key (id), unique key uk_code (id, code), shard key (id))

--@ table-011 | ran | http
create table plain_keys (id int, code varchar(10), key (code), index idx_id (id) using hash, key k_both (id, code))

--@ table-012 | ran | http
create table hash_keys (id int, code varchar(10), key (code) using hash, shard key (id))

--@ table-013 | ran | http
create rowstore table rows_t (id int not null, v text, primary key (id), key (v(10)))

--@ table-014 | ran | http
create rowstore reference table ref_rows (id int not null primary key, v text)

--@ table-015 | ran | http
create reference table ref_t (id int not null primary key, v text)

--@ table-016 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'columnstore table col_t (id int, v text, sort key (id))' at line 1
create columnstore table col_t (id int, v text, sort key (id))

--@ table-017 | ran | http
create table col_key (id int, v text, key (id) using clustered columnstore)

--@ table-018 | ran | session temp
create temporary table temp_t (id int, v text)

--@ table-019 | ran | session temp
insert into temp_t values (1, 'x')

--@ table-020 | ran | session temp
select id, v from temp_t

--@ table-021 | ran | session temp
drop table temp_t

--@ table-022 | ran | session temp
create temporary table if not exists temp_t (id int)

--@ table-023 | ran | session temp
drop temporary table if exists temp_t

--@ table-024 | unsupported | http | 1706 Feature 'Columnstore global temporary table' is not supported by SingleStore.
create global temporary table gtemp_t (id int, v text)

--@ table-025 | ran | http
create rowstore global temporary table gtemp_r (id int primary key, v text)

--@ table-026 | ran | http
create table types_num (a tinyint, b smallint, c mediumint, d int, e integer, f bigint, g tinyint unsigned, h int(11) unsigned, i bit(8), j bool, k boolean)

--@ table-187 | unsupported | http | 1706 Feature 'Zero filled types' is not supported by SingleStore.
create table types_zerofill (a int zerofill)

--@ table-027 | ran | http
create table types_dec (a decimal, b decimal(10, 2), c numeric(5), d float, e double, f real, g double precision, h float(7, 3))

--@ table-028 | ran | http
create table types_text (a char(3), b varchar(255), c text, d tinytext, e mediumtext, f longtext, g binary(4), h varbinary(16), i blob, j longblob, k enum('a', 'b'), l set('x', 'y'))

--@ table-029 | ran | http
create table types_time (a date, b time, c time(6), d datetime, e datetime(6), f timestamp, g timestamp(6), h year)

--@ table-030 | ran | http
create table types_misc (a json, d vector(4), e vector(2, i16), f bson)

--@ table-188 | ran | http
create rowstore table types_geo (b geography, c geographypoint)

--@ table-189 | unsupported | http | 1706 Feature 'GEOGRAPHY column type in COLUMNAR TABLE' is not supported by SingleStore.
create table types_geo_col (b geography)

--@ table-031 | ran | http
create table types_charset (a varchar(10) character set utf8mb4 collate utf8mb4_bin, b text charset latin1, c char(1) binary)

--@ table-032 | ran | http
create table col_opts (a int not null auto_increment, b int null default 5, c varchar(10) comment 'the c', d datetime default current_timestamp on update current_timestamp, primary key (a), shard key (a))

--@ table-033 | ran | http
create table seq_t (id bigint auto_increment as sequence, v text, primary key (id))

--@ table-034 | refused | http | 2376 Sparse compression is a rowstore-only feature.
create table sparse_t (id int, v text sparse, w int null sparse)

--@ table-190 | ran | http
create table sparse_t2 (id int, v text) compression = sparse

--@ table-191 | unsupported | http | 2377 Specifying individual columns as SPARSE but also COMPRESSION = SPARSE for the whole table is not supported. Use one or the other.
create table sparse_t3 (id int, v text sparse) compression = sparse

--@ table-035 | ran | http
create table series_t (ts datetime(6) series timestamp, v double)

--@ table-036 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'as a * 2 persisted int, c text as concat(a, 'x') persisted text)' at line 1
create table computed (a int, b int as a * 2 persisted int, c text as concat(a, 'x') persisted text)

--@ table-192 | ran | http
create table computed2 (a int, b as a * 2 persisted int, c as concat(a, 'x') persisted text)

--@ table-037 | ran | http
create table json_computed (j json, k as j::$k persisted varchar(20))

--@ table-038 | unsupported | http | 1706 Feature 'Check constraints' is not supported by SingleStore.
create table with_check (a int, check (a > 0))

--@ table-039 | unsupported | http | 2752 Foreign keys are not supported. To allow the table to be created remove the foreign key or set the `ignore_foreign_keys` global variable to ignore foreign keys that have no referential action.
create table with_fk (id int, plain_id int, foreign key (plain_id) references plain (a))

--@ table-040 | unsupported | http | 2752 Foreign keys are not supported. To allow the table to be created remove the foreign key or set the `ignore_foreign_keys` global variable to ignore foreign keys that have no referential action.
create table with_fk_unenforced (id int, plain_id int, foreign key (plain_id) references plain (a) not enforced)

--@ table-041 | ran | http
create table vec_idx (id int, emb vector(3) not null, sort key (id), vector index ivf (emb) index_options '{"index_type":"IVF_FLAT"}')

--@ table-042 | ran | http
create table vec_idx2 (id int, emb vector(3) not null, vector index (emb))

--@ table-043 | ran | http
create table ft_idx (id int, body text, title text, fulltext (body))

--@ table-044 | ran | http
create table ft_idx2 (id int, body text, title text, fulltext using version 2 ft_both (body, title))

--@ table-045 | refused | http | 1829 Cannot create an index on column `j` of type JSON
create table mv_idx (id int, j json, multi value index (j))

--@ table-046 | unsupported | http | 1706 Feature 'GEOGRAPHYPOINT column with INDEX USING HASH in COLUMNAR TABLE' is not supported by SingleStore. CREATE ROWSTORE TABLE supports this feature.
create table geo_idx (id int not null, p geographypoint, primary key (id), index (p))

--@ table-047 | ran | http
create rowstore table geo_r (id int not null, p geographypoint, area geography, primary key (id), index (p), index (area))

--@ table-048 | ran | http
create table col_group (a int, b text, c text, column group cg (*))

--@ table-049 | ran | http
create table opts_t (a int) autostats_enabled = true

--@ table-050 | ran | http
create table opts_t2 (a int) autostats_cardinality_mode = incremental, autostats_histogram_mode = create, autostats_sampling = on

--@ table-051 | ran | http
create table opts_t3 (a int) comment = 'a table'

--@ table-052 | ran | http
create table opts_t4 (a int) engine = columnstore

--@ table-053 | ran | http
create table opts_t5 (a int) default charset = utf8mb4 collate = utf8mb4_bin

--@ table-054 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '(columnstore_segment_rows = 102400)' at line 1
create table opts_t6 (a int, sort key (a)) with (columnstore_segment_rows = 102400)

--@ table-055 | ran | http
create table opts_t7 (a int) auto_increment = 100

--@ table-056 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'partition by hash (a) partitions 4' at line 1
create table partitioned (a int) partition by hash (a) partitions 4

--@ table-057 | ran | http
create table like_t like keyed

--@ table-058 | ran | http
create table as_select as select a, b from plain

--@ table-059 | ran | http
create table as_select2 (shard key (id)) as select id, name from keyed

--@ table-060 | ran | http
create table as_select3 select 1 as x

--@ table-061 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'table replaced (a int)' at line 1
create or replace table replaced (a int)

--@ table-062 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'rowstore table replaced_r (a int)' at line 1
create or replace rowstore table replaced_r (a int)

--@ table-063 | ran | http
create table `Quoted Name` (`a b` int, `select` text)

--@ table-064 | ran | http
create table dbt_s2_dialect.qualified (a int)

--@ table-065 | denied | http | 1142 CREATE command denied to user 'dbt_s2_dialect'@'%' for table 'qualified'
create table l7_elsewhere.qualified (a int)

--@ table-066 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create table l7_elsewhere.qualified (a int,)

--@ table-067 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create table bad1 (a)

--@ table-068 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create table bad2 ()

--@ table-069 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create table bad3 (a int, primary key)

--@ table-070 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create table bad4 (a int not)

--@ table-071 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create table bad5 (a varchar)

--@ table-072 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'int)' at line 1
create table bad6 (shard int)

--@ table-073 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'true' at line 1
create table bad7 (a int) autostats_enabled true

--@ table-074 | unsupported | http | 1706 Feature 'Tables with multiple SHARD and/or FOREIGN SHARD keys' is not supported by SingleStore.
create table bad8 (a int, shard key (a), shard key (a))

--@ table-075 | refused | http | 1744 The unique key named: 'PRIMARY(b)' cannot be created because unique keys must contain all columns of the shard key '(a)'. See https://docs.singlestore.com/docs/unique-key-restrictions for details on restrictions on unique keys in SingleStore.
create table bad9 (a int, b text, primary key (b), shard key (a))

--@ table-076 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'no_such_type)' at line 1
create table bad10 (a no_such_type)

--@ table-077 | refused | http | 1050 Table 'plain' already exists
create table plain (a int)

--@ table-078 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'partition by range (a) (partition p0 values less than (10))' at line 1
create table bad11 (a int) partition by range (a) (partition p0 values less than (10))

--@ table-079 | refused | http | 1896 The unique key named: 'a(a)' cannot be created because unique keys must contain all columns of the shard key. This table has no shard key. See https://docs.singlestore.com/docs/unique-key-restrictions for details on restrictions on unique keys in SingleStore.
create table bad12 (a serial)

--@ table-080 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'generated always as (1) stored)' at line 1
create table bad13 (a int generated always as (1) stored)

--@ table-081 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'unlogged table bad14 (a int)' at line 1
create unlogged table bad14 (a int)

--@ table-082 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'versioning' at line 1
create table bad15 (a int) with system versioning

--@ table-083 | ran | http
create index idx_b on plain (b(10))

--@ table-084 | ran | http
create index idx_a on plain (a) using hash

--@ table-085 | refused | http | 1749 MemSQL Distributed only supports online ALTER TABLE. The requested ALTER TABLE cannot be performed online because it adds unique/primary/foreign index `idx_u`.
create unique index idx_u on rows_t (id, v(10))

--@ table-086 | ran | http
create index idx_cols on keyed (id, name)

--@ table-087 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'fulltext index ft_new on plain (b)' at line 1
create fulltext index ft_new on plain (b)

--@ table-088 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'vector' at line 1
create index vec_new on vec_idx2 (emb) using vector

--@ table-089 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'on plain (a)' at line 1
create index on plain (a)

--@ table-090 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
create index idx_bad on plain ()

--@ table-091 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
create index idx_missing on missing_table (a)

--@ table-092 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'concurrently on plain (a)' at line 1
create index idx_concurrent concurrently on plain (a)

--@ table-093 | ran | http
drop index idx_b on plain

--@ table-094 | ran | http
drop index idx_a on plain

--@ table-095 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'if exists idx_none on plain' at line 1
drop index if exists idx_none on plain

--@ table-096 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop index idx_b

--@ table-097 | ran | http
alter table plain add column c int

--@ table-098 | ran | http
alter table plain add c2 varchar(10) not null default 'x' after a

--@ table-099 | ran | http
alter table plain add column c3 int first

--@ table-100 | ran | http
alter table plain add (c4 int, c5 int)

--@ table-101 | ran | http
alter table plain drop column c5

--@ table-102 | ran | http
alter table plain drop c4

--@ table-103 | unsupported | http | 1890 ALTER TABLE which modifies column `c` from NULL to NOT NULL is not supported on a columnstore table.
alter table plain modify column c int not null default 0

--@ table-104 | unsupported | http | 1890 ALTER TABLE which modifies nullability of column `c2` is not supported on a columnstore table.
alter table plain modify c2 varchar(20)

--@ table-105 | ran | http
alter table plain change c c_renamed

--@ table-106 | ran | http
alter table plain change column c_renamed c_new

--@ table-193 | unsupported | http | 1706 Feature 'ALTER TABLE CHANGE to modify column type' is not supported by SingleStore. Use MODIFY to change a column's type.
alter table plain change c_new c_other int

--@ table-107 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'column c to c_new' at line 1
alter table plain rename column c to c_new

--@ table-108 | ran | http
alter table plain alter column c_new set default 1

--@ table-109 | ran | http
alter table plain alter c_new drop default

--@ table-110 | ran | http
alter table plain add index idx_c (c_new)

--@ table-111 | ran | http
alter table plain add key (c3)

--@ table-112 | ran | http
alter table plain drop index idx_c

--@ table-113 | ran | http
alter table plain drop key c3

--@ table-114 | unsupported | http | 1890 ALTER TABLE which changes index `PRIMARY` is not supported on a columnstore table.
alter table keyed drop primary key

--@ table-115 | refused | http | 2870 A primary key cannot be added to a table after creation.
alter table plain add primary key (a)

--@ table-116 | refused | http | 1896 The unique key named: 'a(a)' cannot be created because unique keys must contain all columns of the shard key. This table has no shard key. See https://docs.singlestore.com/docs/unique-key-restrictions for details on restrictions on unique keys in SingleStore.
alter table plain add unique key (a)

--@ table-117 | ran | http
alter table plain add fulltext (b)

--@ table-118 | ran | http
alter table vec_idx2 add vector index vi (emb) index_options '{"index_type":"AUTO"}'

--@ table-119 | ran | http
alter table plain rename to plain2

--@ table-120 | ran | http
alter table plain2 rename plain

--@ table-121 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'rename table plain to plain3' at line 1
rename table plain to plain3

--@ table-122 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'rename table plain3 to plain, keyed to keyed2' at line 1
rename table plain3 to plain, keyed to keyed2

--@ table-123 | ran | http
alter table plain comment = 'renamed back'

--@ table-124 | ran | http
alter table plain auto_increment = 10

--@ table-125 | ran | http
alter table plain autostats_enabled = off

--@ table-126 | ran | http
alter table col_group drop column group cg

--@ table-127 | ran | http
alter table col_group add column group cg2 (*)

--@ table-128 | ran | http
alter online table plain add column c6 int

--@ table-129 | ran | http
alter table plain add column c7 int, drop column c6

--@ table-130 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'timeout 60 add column c8 int' at line 1
alter table plain timeout 60 add column c8 int

--@ table-131 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'set columnstore_segment_rows = 50000' at line 1
alter table plain set columnstore_segment_rows = 50000

--@ table-132 | unsupported | http | 1706 Feature 'Check constraints' is not supported by SingleStore.
alter table plain add constraint ck check (a > 0)

--@ table-133 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'constraint ck' at line 1
alter table plain drop constraint ck

--@ table-134 | unsupported | http | 1706 Feature 'ALTER TABLE CONVERT TO ...' is not supported by SingleStore.
alter table plain convert to character set utf8mb4

--@ table-135 | ran | http
alter table plain engine = rowstore

--@ table-136 | unsupported | http | 1890 ALTER TABLE which modifies type of column `c_new` from 'INT' to 'BIGINT' is not supported on a columnstore table.
alter table plain modify column c_new bigint unsigned

--@ table-137 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
alter table plain add column

--@ table-138 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
alter table plain drop

--@ table-139 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
alter table plain rename

--@ table-140 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'int' at line 1
alter table plain add column c int int

--@ table-141 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
alter table missing_table add column c int

--@ table-142 | refused | http | 1091 Can't DROP 'missing_column'; check that column/key exists
alter table plain drop column missing_column

--@ table-143 | denied | http | 1142 ALTER command denied to user 'dbt_s2_dialect'@'%' for table 'plain'
alter table l7_elsewhere.plain add column c int

--@ table-144 | ran | http
create view v1 as select a, b from plain

--@ table-145 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'view v1 as select a from plain where a > 0' at line 1
create or replace view v1 as select a from plain where a > 0

--@ table-146 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '(x, y) as select a, b from plain' at line 1
create view v2 (x, y) as select a, b from plain

--@ table-147 | ran | http
create view v3 as select p.a, k.name from plain p join keyed k on k.id = p.a

--@ table-148 | ran | http
create view v4 as with x as (select a from plain) select a from x

--@ table-149 | ran | http
create definer = current_user sql security invoker view v5 as select 1 as one

--@ table-150 | ran | http
create algorithm = merge view v6 as select a from plain

--@ table-151 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'check option' at line 1
create view v7 as select a from plain with check option

--@ table-152 | ran | http
alter view v1 as select a, b from plain

--@ table-153 | refused | http | 1054 Unknown column 'missing_column' in 'field list'
create view v8 as select missing_column from plain

--@ table-154 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
create view v9 as

--@ table-155 | refused | http | 1050 Table 'v1' already exists
create view v1 as select 1

--@ table-156 | refused | http | 1716 Operation 'CREATE MATERIALIZED VIEW without GROUP BY' is not allowed. Please add a GROUP BY clause to the select statement.
create materialized view mv1 as select a from plain

--@ table-157 | unread | http | 1142 CREATE VIEW command denied to user 'dbt_s2_dialect'@'%' for table 'v' / its twin with ) ( added: 1142 CREATE VIEW command denied to user 'dbt_s2_dialect'@'%' for table 'v'
create view l7_elsewhere.v as select 1

--@ table-158 | ran | http
drop view v1

--@ table-159 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ', v3' at line 1
drop view if exists v2, v3

--@ table-160 | ran | http
drop view if exists v_none

--@ table-161 | refused | http | 1051 Unknown table 'v_none'
drop view v_none

--@ table-162 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop view

--@ table-163 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
create database l7_elsewhere

--@ table-164 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
create database if not exists l7_elsewhere partitions 2

--@ table-165 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
create database l7_elsewhere default charset = utf8mb4

--@ table-166 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
create database l7_elsewhere partitions

--@ table-167 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
create database l7_elsewhere with sync durability

--@ table-168 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-definition-language-ddl/create-database/ | names a place outside the container
create database l7_elsewhere on s3 'bucket/path' config '{}' credentials '{}'

--@ table-169 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
create schema l7_elsewhere

--@ table-170 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'default charset = utf8mb4' at line 1
alter database dbt_s2_dialect default charset = utf8mb4

--@ table-171 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'durability' at line 1
alter database l7_elsewhere set sync durability

--@ table-197 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
alter database l7_elsewhere set async replication

--@ table-198 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
alter database l7_elsewhere with sync replication

--@ table-199 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'replication' at line 1
alter database l7_elsewhere set replication

--@ table-172 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
drop database l7_elsewhere

--@ table-173 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
drop database if exists l7_elsewhere

--@ table-174 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
drop database if exists l7_elsewhere force

--@ table-175 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop database

--@ table-176 | ran | http
drop table if exists plain_none

--@ table-177 | refused | http | 1051 Unknown table 'plain_none'
drop table plain_none

--@ table-178 | ran | http
drop table if exists like_t force

--@ table-179 | ran | http
drop table as_select3 force

--@ table-180 | unsupported | http | 1706 Feature 'Dropping more than one table in a single query' is not supported by SingleStore.
drop table if exists as_select, as_select2

--@ table-181 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'cascade' at line 1
drop table types_num, types_dec cascade

--@ table-182 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'restrict' at line 1
drop table types_text restrict

--@ table-183 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop table

--@ table-184 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop table if exists

--@ table-185 | denied | http | 1142 DROP command denied to user 'dbt_s2_dialect'@'%' for table 'plain'
drop table l7_elsewhere.plain

--@ table-186 | ran | http
drop tables types_time
