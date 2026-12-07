-- Dialect corpus: pipelines. The scratch user has no right to pipelines: a pipeline that the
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

--@ pipeline-001 | ran | http
create table t (id bigint, name text, amount decimal(12,2), j json, loaded datetime(6), shard key (id))

--@ pipeline-002 | ran | http
create procedure load_rows(batch query(id bigint, name text)) as
begin
    insert into t (id, name) select id, name from batch;
end

--@ pipeline-003 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_fs as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t

--@ pipeline-004 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'tabel t' at line 1
create pipeline pl_fs as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into tabel t

--@ pipeline-005 | denied | http | 1142 CREATE OR REPLACE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
create or replace pipeline pl_fs as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t fields terminated by ','

--@ pipeline-006 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline if not exists pl_fs as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t

--@ pipeline-007 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_csv as load data fs '/tmp/dbt_s2_dialect_none/orders/*.csv'
into table t
fields terminated by ',' enclosed by '"' escaped by '\\'
lines terminated by '\n' starting by ''
ignore 1 lines
(id, name, @amount)
set amount = @amount / 100, loaded = now(6)

--@ pipeline-008 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_opts as load data fs '/tmp/dbt_s2_dialect_none/*.csv'
batch_interval 2500
max_partitions_per_batch 4
max_retries_per_batch_partition 3
max_offsets_per_batch_partition 100
into table t

--@ pipeline-009 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_errors as load data fs '/tmp/dbt_s2_dialect_none/*.csv' skip duplicate key errors into table t

--@ pipeline-010 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_errors2 as load data fs '/tmp/dbt_s2_dialect_none/*.csv' skip all errors into table t

--@ pipeline-011 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'skip parser errors into table t' at line 1
create pipeline pl_errors3 as load data fs '/tmp/dbt_s2_dialect_none/*.csv' skip constraint errors skip parser errors into table t

--@ pipeline-012 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_replace as load data fs '/tmp/dbt_s2_dialect_none/*.csv' replace into table t

--@ pipeline-013 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_ignore as load data fs '/tmp/dbt_s2_dialect_none/*.csv' ignore into table t

--@ pipeline-014 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_upsert as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t (id, name) on duplicate key update name = values(name)

--@ pipeline-015 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_json as load data fs '/tmp/dbt_s2_dialect_none/*.json' into table t format json (id <- id, name <- person::name default 'unknown', j <- %)

--@ pipeline-016 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_json2 as load data fs '/tmp/dbt_s2_dialect_none/*.json' into table t format json (id <- id, @n <- name) set name = upper(@n)

--@ pipeline-017 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_avro as load data fs '/tmp/dbt_s2_dialect_none/*.avro' into table t format avro (id <- %::id, name <- %::name)

--@ pipeline-018 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_parquet as load data fs '/tmp/dbt_s2_dialect_none/*.parquet' into table t format parquet (id <- id, name <- name)

--@ pipeline-019 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'dbt_s2_dialect'
create pipeline pl_proc as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into procedure load_rows fields terminated by ','

--@ pipeline-020 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_kafka as load data kafka '127.0.0.1:9/orders' into table t

--@ pipeline-021 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_kafka2 as load data kafka '127.0.0.1:9/orders' batch_interval 100 into table t format json (id <- id)

--@ pipeline-022 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_kafka3 as load data kafka '127.0.0.1:9/orders' config '{"kafka_version":"2.0.0"}' credentials '{}' into table t

--@ pipeline-023 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create aggregator pipeline pl_agg as load data kafka '127.0.0.1:9/orders' into table t

--@ pipeline-024 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'compression gzip' at line 1
create pipeline pl_compressed as load data fs '/tmp/dbt_s2_dialect_none/*.csv.gz' into table t compression gzip

--@ pipeline-025 | denied | http | 1142 CREATE PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 't'
create pipeline pl_where as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t (id, name) where id > 0

--@ pipeline-026 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'into table t' at line 1
create pipeline pl_bad1 as load data into table t

--@ pipeline-027 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t' at line 1
create pipeline pl_bad2 load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t

--@ pipeline-028 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'into table t' at line 1
create pipeline pl_bad3 as load data fs into table t

--@ pipeline-029 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'max_errors 5' at line 1
create pipeline pl_bad4 as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t max_errors 5

--@ pipeline-030 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'xml' at line 1
create pipeline pl_bad5 as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t format xml

--@ pipeline-031 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
create pipeline pl_bad6 as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table

--@ pipeline-032 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t' at line 1
create pipeline as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t

--@ pipeline-033 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'into table t' at line 1
create pipeline pl_bad7 as load data fs '/tmp/dbt_s2_dialect_none/*.csv' batch_interval into table t

--@ pipeline-034 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'select * from t' at line 1
create pipeline pl_bad8 as select * from t

--@ pipeline-035 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_s3 as load data s3 'bucket/orders/*.csv' config '{"region":"eu-west-1"}' credentials '{"aws_access_key_id":"x","aws_secret_access_key":"y"}' into table t

--@ pipeline-036 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_gcs as load data gcs 'bucket/orders' credentials '{}' into table t

--@ pipeline-037 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_azure as load data azure 'container/orders' credentials '{}' into table t

--@ pipeline-038 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_hdfs as load data hdfs 'hdfs://name.example:8020/orders' into table t

--@ pipeline-039 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_link as load data link some_link 'bucket/orders' into table t

--@ pipeline-040 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_transform as load data kafka 'broker.example:9092/orders' with transform ('http://files.example/t.tar.gz', 'run.py', '') into table t

--@ pipeline-041 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/create-pipeline/ | names a place outside the container
create pipeline pl_mongo as load data mongodb 'db.collection' config '{}' credentials '{}' into table t format avro

--@ pipeline-042 | denied | http | 1142 START PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
start pipeline pl_fs

--@ pipeline-043 | denied | http | 1142 START PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
start pipeline pl_fs foreground

--@ pipeline-044 | denied | http | 1142 START PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
start pipeline pl_fs foreground limit 1 batches

--@ pipeline-045 | denied | http | 1142 START PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
start pipeline if not running pl_fs

--@ pipeline-046 | ran | http
start all pipelines

--@ pipeline-047 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
start pipeline

--@ pipeline-048 | denied | http | 1142 STOP PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
stop pipeline pl_fs

--@ pipeline-049 | denied | http | 1142 STOP PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
stop pipeline if running pl_fs

--@ pipeline-050 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'detach pipeline' at line 1
stop pipeline pl_fs detach pipeline

--@ pipeline-051 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'detach' at line 1
stop pipeline if running pl_fs detach

--@ pipeline-052 | ran | http
stop all pipelines

--@ pipeline-053 | denied | http | 1142 START PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
test pipeline pl_fs

--@ pipeline-054 | denied | http | 1142 START PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
test pipeline pl_fs limit 1

--@ pipeline-055 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
test pipeline

--@ pipeline-056 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs set batch_interval 1000

--@ pipeline-057 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs set max_partitions_per_batch 2

--@ pipeline-058 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs set offsets earliest

--@ pipeline-059 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs set offsets latest

--@ pipeline-060 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs set offsets '{"0":100}'

--@ pipeline-061 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs set transform ('x', 'y', '')

--@ pipeline-062 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs reload transform

--@ pipeline-063 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs drop file '/tmp/dbt_s2_dialect_none/a.csv'

--@ pipeline-064 | denied | http | 1142 ALTER PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
alter pipeline pl_fs drop orphan files

--@ pipeline-065 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'field terminated by ';'' at line 1
alter pipeline pl_fs field terminated by ';'

--@ pipeline-066 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
alter pipeline pl_fs set

--@ pipeline-067 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/pipelines-commands/extract-pipeline-into-outfile/ | names a file
extract pipeline pl_fs into outfile '/tmp/dbt_s2_dialect_none/batch'

--@ pipeline-068 | denied | http | 1142 DROP PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
drop pipeline pl_fs

--@ pipeline-069 | denied | http | 1142 DROP PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
drop pipeline if exists pl_fs

--@ pipeline-070 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop pipeline

--@ pipeline-071 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'pipeline pl_fs' at line 1
flush pipeline pl_fs

--@ pipeline-080 | denied | http | 1142 DETACH PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
detach pipeline pl_fs

--@ pipeline-081 | denied | http | 1142 DETACH PIPELINE command denied to user 'dbt_s2_dialect'@'%' for table 'pl_fs'
detach pipeline if exists pl_fs

--@ pipeline-082 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
detach pipeline

--@ pipeline-072 | ran | http
show pipelines

--@ pipeline-073 | ran | http
show pipelines like 'pl%'

--@ pipeline-074 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'dbt_s2_dialect'
show create pipeline pl_fs

--@ pipeline-075 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'dbt_s2_dialect'
show create pipeline pl_fs extended

--@ pipeline-076 | ran | http
select * from information_schema.pipelines

--@ pipeline-077 | ran | http
select * from information_schema.pipelines_files where pipeline_name = 'pl_fs'

--@ pipeline-078 | ran | http
select * from information_schema.pipelines_errors limit 1

--@ pipeline-079 | ran | http
select * from information_schema.pipelines_batches_summary limit 1
