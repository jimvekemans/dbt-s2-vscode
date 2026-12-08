-- Dialect corpus: variables, session settings and transactions.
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

--@ session-001 | ran | http
create table s (a int not null, b text, primary key (a))

--@ session-002 | ran | http
create rowstore table r (k int not null, v text, primary key (k))

--@ session-104 | ran | http
insert into s values (1, 'one'), (2, 'two')

--@ session-003 | ran | session vars
set @x = 1

--@ session-004 | ran | session vars
set @y := 'text', @z = @x + 1

--@ session-005 | ran | session vars
select @x, @y, @z

--@ session-006 | syntax | session vars | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ':= 5' at line 1
select @x := 5

--@ session-007 | ran | session vars
set @j = '{"k":1}' :> json

--@ session-008 | ran | session vars
select @j::k

--@ session-009 | ran | session vars
select a into @first from s order by a limit 1

--@ session-010 | ran | session vars
set @list = (select group_concat(a) from s)

--@ session-011 | syntax | session vars | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '= 1' at line 1
set @ = 1

--@ session-012 | syntax | session vars | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '1' at line 1
set @x 1

--@ session-013 | ran | session settings
set session sql_select_limit = 100

--@ session-014 | ran | session settings
set sql_select_limit = default

--@ session-015 | ran | session settings
set @@session.sql_select_limit = 50

--@ session-016 | ran | session settings
set @@sql_select_limit = 50

--@ session-017 | ran | session settings
set local sql_select_limit = 10

--@ session-018 | ran | session settings
set session sql_mode = 'STRICT_ALL_TABLES'

--@ session-019 | ran | session settings
set sql_mode = concat(@@sql_mode, ',ANSI_QUOTES')

--@ session-020 | refused | session settings | 2563 Cannot set utf8mb4 character set or collation to a session value that differs from the global value of the variable. Use SET GLOBAL to change the character set or collation globally, and then use SET SESSION to match the session value accordingly.
set session collation_connection = utf8mb4_general_ci

--@ session-021 | ran | session settings
set names utf8mb4

--@ session-022 | ran | session settings
set names utf8mb4 collate utf8mb4_bin

--@ session-023 | syntax | session settings | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
set names default

--@ session-024 | ran | session settings
set character set utf8mb4

--@ session-025 | ran | session settings
set charset utf8mb4

--@ session-026 | ran | session settings
set session time_zone = '+00:00'

--@ session-027 | ran | session settings
set time_zone = 'Europe/Brussels'

--@ session-028 | ran | session settings
set session resource_pool = default_pool

--@ session-029 | ran | session settings
set session interpreter_mode = interpret_first

--@ session-030 | ran | session settings
set session optimizer_disable_subselect_to_join = on

--@ session-031 | ran | session settings
set session sql_select_limit = 100, @a = 1

--@ session-032 | refused | session settings | 1193 Unknown system variable 'no_such_variable'
set session no_such_variable = 1

--@ session-033 | refused | session settings | 1232 Incorrect argument type to variable 'sql_select_limit'
set session sql_select_limit = 'many'

--@ session-034 | syntax | session settings | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
set session sql_select_limit

--@ session-035 | refused | session settings | 1193 Unknown system variable 'session'
set session = 1

--@ session-036 | unread | session settings | 1227 Access denied; you need (at least one of) the SUPER, SYSTEM_VARIABLES_ADMIN privilege(s) for this operation / its twin with ) ( added: 1227 Access denied; you need (at least one of) the SUPER, SYSTEM_VARIABLES_ADMIN privilege(s) for this operation
set global max_connections = 100000

--@ session-037 | syntax | session settings | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '=' at line 1
set global max_connections =

--@ session-038 | unread | session settings | 1227 Access denied; you need (at least one of) the SUPER, SYSTEM_VARIABLES_ADMIN privilege(s) for this operation / its twin with ) ( added: 1227 Access denied; you need (at least one of) the SUPER, SYSTEM_VARIABLES_ADMIN privilege(s) for this operation
set @@global.sync_permissions = on

--@ session-039 | syntax | session settings | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'max_connections = 10' at line 1
set persist max_connections = 10

--@ session-040 | unread | session settings | 1227 Access denied; you need (at least one of) the SUPER, SYSTEM_VARIABLES_ADMIN privilege(s) for this operation / its twin with ) ( added: 1227 Access denied; you need (at least one of) the SUPER, SYSTEM_VARIABLES_ADMIN privilege(s) for this operation
set cluster max_connections = 10

--@ session-041 | ran | session settings
set transaction isolation level read committed

--@ session-042 | ran | session settings
set session transaction isolation level read committed

--@ session-043 | ran | session settings
set autocommit = 1

--@ session-044 | syntax | session settings | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'all' at line 1
set role all

--@ session-045 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/security-management-commands/set-password/ | changes a user
set password = 'not-a-password'

--@ session-046 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/security-management-commands/set-password/ | changes a user
set password for 'dbt_s2_dialect'@'%' = password('x')

--@ session-047 | refused | http | 1716 Operation 'changing a locked session' is not allowed.
use dbt_s2_dialect

--@ session-048 | refused | http | 1716 Operation 'changing a locked session' is not allowed.
use `dbt_s2_dialect`

--@ session-049 | refused | http | 1716 Operation 'changing a locked session' is not allowed.
use l7_elsewhere

--@ session-050 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
use

--@ session-051 | refused | http | 1716 Operation 'changing a locked session' is not allowed.
use information_schema

--@ session-052 | ran | session tx
begin

--@ session-053 | ran | session tx
insert into r values (1, 'one')

--@ session-054 | ran | session tx
rollback

--@ session-055 | ran | session tx
start transaction

--@ session-056 | ran | session tx
insert into r values (2, 'two')

--@ session-057 | ran | session tx
commit

--@ session-058 | syntax | session tx | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'read only' at line 1
start transaction read only

--@ session-059 | syntax | session tx | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'consistent snapshot' at line 1
start transaction with consistent snapshot

--@ session-060 | ran | session tx
commit work

--@ session-061 | ran | session tx
begin work

--@ session-062 | ran | session tx
savepoint sp1

--@ session-063 | ran | session tx
rollback to savepoint sp1

--@ session-064 | refused | session tx | 1305 SAVEPOINT sp1 does not exist
release savepoint sp1

--@ session-065 | ran | session tx
rollback work

--@ session-066 | ran | session tx
commit and chain

--@ session-067 | ran | session tx
rollback and no chain

--@ session-068 | syntax | session tx | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'xa start 'x1'' at line 1
xa start 'x1'

--@ session-069 | syntax | session tx | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'transaction' at line 1
begin transaction

--@ session-070 | syntax | session tx | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'end' at line 1
end

--@ session-071 | syntax | session tx | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'abort' at line 1
abort

--@ session-072 | ran | session locks
lock tables r read

--@ session-073 | ran | session locks
unlock tables

--@ session-074 | syntax | session locks | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'table r write' at line 1
lock table r write

--@ session-075 | refused | session locks | 1128 Function 'dbt_s2_dialect.get_lock' is not defined
select get_lock('l7', 1), release_lock('l7')

--@ session-076 | syntax | session prepared | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'st from 'select a from s where a = ?'' at line 1
prepare st from 'select a from s where a = ?'

--@ session-077 | ran | session prepared
set @p = 1

--@ session-078 | syntax | session prepared | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'execute st using @p' at line 1
execute st using @p

--@ session-079 | syntax | session prepared | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'deallocate prepare st' at line 1
deallocate prepare st

--@ session-080 | syntax | session prepared | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'prepare st' at line 1
drop prepare st

--@ session-081 | syntax | session prepared | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'st2 from @statement_text' at line 1
prepare st2 from @statement_text

--@ session-082 | syntax | session prepared | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'execute immediate 'select 1'' at line 1
execute immediate 'select 1'

--@ session-083 | ran | http
select @@session.sql_mode, @@sql_select_limit, @@autocommit

--@ session-084 | refused | http | 1193 Unknown system variable 'no_such_variable'
select @@global.no_such_variable

--@ session-085 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select @@

--@ session-086 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/kill-connection-and-kill-query/ | ends another connection
kill query 1

--@ session-087 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/kill-connection-and-kill-query/ | ends another connection
kill connection 1

--@ session-088 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/kill-connection-and-kill-query/ | ends another connection
kill 1

--@ session-089 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/security-management-commands/create-user/ | changes the cluster's users
create user 'l7_someone'@'%' identified by 'not-a-password'

--@ session-090 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/security-management-commands/drop-user/ | changes the cluster's users
drop user 'l7_someone'@'%'

--@ session-091 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/security-management-commands/create-role/ | changes the cluster's users
create role 'l7_role'

--@ session-092 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'dbt_s2_dialect'
grant select on dbt_s2_dialect.* to 'dbt_s2_dialect'@'%'

--@ session-093 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
grant select on dbt_s2_dialect.* to

--@ session-094 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
revoke insert on l7_elsewhere.* from 'dbt_s2_dialect'@'%'

--@ session-095 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/flush-tables/ | acts on the whole cluster
flush tables

--@ session-096 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/cluster-management-commands/rebalance-partitions/ | acts on the whole cluster
rebalance partitions on dbt_s2_dialect

--@ session-097 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/snapshot-database/ | acts on the whole cluster
snapshot database dbt_s2_dialect

--@ session-098 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/backup-database/ | names a place outside the container
backup database dbt_s2_dialect to '/tmp/dbt_s2_dialect_none/'

--@ session-099 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/backup-database/ | names a place outside the container
backup database dbt_s2_dialect to s3 'bucket/backups' config '{}' credentials '{}'

--@ session-100 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/operational-commands/restore-database/ | names a place outside the container
restore database dbt_s2_dialect from '/tmp/dbt_s2_dialect_none/'

--@ session-101 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/security-management-commands/create-link/ | names a place outside the container
create link some_link as s3 credentials '{}' config '{}'

--@ session-102 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/resource-pool-commands/create-resource-pool/ | acts on the whole cluster
create resource pool l7_pool with memory_percentage = 10

--@ session-103 | unsupported | http | 1706 Feature 'Dropping more than one table in a single query' is not supported by SingleStore.
drop table s, r
