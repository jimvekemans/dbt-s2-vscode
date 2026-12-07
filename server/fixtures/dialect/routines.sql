-- Dialect corpus: procedures, functions and aggregates.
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

--@ routine-001 | ran | http
create table s (a int not null, b text, primary key (a), shard key (a))

--@ routine-002 | ran | http
create table orders (id bigint not null, batch_id bigint, amount decimal(12,2), status varchar(20), primary key (id), shard key (id))

--@ routine-003 | ran | http
create table audit (at datetime(6), what text)

--@ routine-004 | ran | http
insert into s values (1, 'one'), (2, 'two')

--@ routine-005 | ran | http
insert into orders values (1, 7, 10.00, 'new'), (2, 7, 20.00, 'new'), (3, 8, 5.00, 'paid')

--@ routine-006 | ran | http
create procedure p_empty() as begin end

--@ routine-007 | ran | http
create procedure p_echo() as begin echo select 1 as one; end

--@ routine-008 | ran | http
create or replace procedure p_echo() as
begin
    echo select a, b from s order by a;
end

--@ routine-009 | ran | http
create or replace procedure load_orders(batch_id bigint) as
declare
    total decimal(12,2) = 0;
    n int = 0;
    q query(amount decimal(12,2)) = select amount from orders where orders.batch_id = batch_id;
begin
    for r in collect(q) loop
        total = total + r.amount;
        n += 1;
    end loop;
    insert into audit values (now(6), concat('batch ', batch_id, ': ', n, ' orders, ', total));
    echo select n as orders, total as amount;
end

--@ routine-134 | ran | http
create or replace procedure load_batch(wanted_batch bigint) as
declare
    total decimal(12,2) = 0;
    n int = 0;
    q query(amount decimal(12,2)) = select amount from orders where batch_id = wanted_batch;
begin
    for r in collect(q) loop
        total = total + r.amount;
        n += 1;
    end loop;
    insert into audit values (now(6), concat('batch ', wanted_batch, ': ', n, ' orders, ', total));
    echo select n as orders, total as amount;
end

--@ routine-135 | ran | http
call load_batch(7)

--@ routine-010 | refused | http | 1343 Compilation error in function `dbt_s2_dialect`.`load_orders` near line 5: ambiguous parameter "batch_id"
call load_orders(7)

--@ routine-011 | unsupported | http | 1706 Feature 'ECHO of stored procedures that do not return scalar expressions' is not supported by SingleStore.
echo load_orders(8)

--@ routine-012 | refused | http | 1582 Function 'load_orders' expects 1 arguments, but received 0 arguments
call load_orders()

--@ routine-013 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
call load_orders

--@ routine-014 | refused | http | 1128 Function 'dbt_s2_dialect.missing_procedure' is not defined
call missing_procedure(1)

--@ routine-015 | ran | http
create or replace procedure p_params(a int, b varchar(10) not null default 'x', c decimal(10,2) null default null) as
begin
    insert into audit values (now(), concat(a, b, ifnull(c, 0)));
end

--@ routine-136 | refused | http | 1950 You cannot have a non-default parameter after a default parameter
create or replace procedure p_bad_defaults(a int default 1, b int) as begin end

--@ routine-016 | ran | http
call p_params(1, 'y', 2.5)

--@ routine-017 | ran | http
call p_params(1)

--@ routine-018 | ran | http
create or replace procedure p_returns() returns int as
begin
    return 42;
end

--@ routine-019 | ran | http
echo p_returns()

--@ routine-020 | ran | http
create or replace procedure p_returns_null() returns int not null as begin return 1; end

--@ routine-021 | ran | http
create or replace procedure p_vars() as
declare
    x int = 1;
    y text;
    z int not null = 2;
    w int default 3;
    v int := 4;
begin
    x = x + 1;
    x += 1;
    x -= 1;
    x *= 2;
    x /= 2;
    x := 5;
    y = 'set';
    z = w + v;
    echo select x, y, z;
end

--@ routine-022 | ran | http
call p_vars()

--@ routine-023 | ran | http
create or replace procedure p_if(x int) as
begin
    if x > 1 then
        echo select 'big';
    elsif x = 1 then
        echo select 'one';
    elseif x = 0 then
        echo select 'zero';
    else
        echo select 'small';
    end if;
end

--@ routine-024 | ran | http
call p_if(0)

--@ routine-025 | ran | http
create or replace procedure p_case(x int) as
declare
    r text;
begin
    case x
        when 1 then r = 'one';
        when 2 then r = 'two';
        else r = 'other';
    end case;
    case
        when x > 10 then r = concat(r, '+');
        else r = concat(r, '-');
    end case;
    echo select r;
end

--@ routine-026 | ran | http
call p_case(2)

--@ routine-027 | ran | http
create or replace procedure p_loops() as
declare
    x int = 0;
    a array(int) = create_array(3);
begin
    while x < 10 loop
        x += 1;
    end loop;
    for i in 1 .. 10 loop
        x += i;
    end loop;
    for i in reverse 10 .. 1 loop
        x -= 1;
    end loop;
    for i in 0 .. length(a) - 1 loop
        a[i] = i * 2;
    end loop;
    for e in a loop
        x += e;
    end loop;
    loop
        exit when x > 100;
        x += 7;
        continue when x % 2 = 0;
        x += 1;
    end loop;
    echo select x;
end

--@ routine-028 | ran | http
call p_loops()

--@ routine-029 | ran | http
create or replace procedure p_labels() as
declare
    x int = 0;
begin
    <<outer>>
    loop
        x += 1;
        exit outer when x > 3;
    end loop outer;
end

--@ routine-030 | ran | http
create or replace procedure p_for_step() as
declare
    x int = 0;
begin
    for i in 1 .. 10 by 2 loop
        x += i;
    end loop;
end

--@ routine-031 | ran | http
create or replace procedure p_records() as
declare
    r record(a int, b text) = row(1, 'x');
    m array(array(int)) = create_array(2);
    arr array(int) = create_array(2);
    second int;
    n int;
begin
    r.a = 2;
    r.b = concat(r.b, 'y');
    m[0] = create_array(1);
    m[0][0] = r.a;
    arr[1] = 9;
    second = arr[1];
    n = length(m);
    echo select second, n;
end

--@ routine-032 | ran | http
call p_records()

--@ routine-033 | ran | http
create or replace procedure p_query(x int) returns query(a int, b text) as
declare
    q query(a int, b text) = select a, b from s where a >= x;
begin
    return q;
end

--@ routine-034 | ran | http
echo p_query(1)

--@ routine-035 | ran | http
create or replace procedure p_scalar() as
declare
    q query(n bigint) = select count(*) from s;
    n bigint;
    m bigint;
    first_b text;
begin
    n = scalar(q);
    select count(*) into m from orders;
    select b into first_b from s order by a limit 1;
    echo select n, m, first_b;
end

--@ routine-036 | ran | http
call p_scalar()

--@ routine-037 | ran | http
create or replace procedure p_dml(x int) as
begin
    update orders set status = 'seen' where batch_id = x;
    delete from audit where at < now() - interval 1 day;
    insert into audit select now(), status from orders where batch_id = x;
end

--@ routine-038 | ran | http
call p_dml(7)

--@ routine-039 | refused | http | 2308 unrecognized exception condition "er_dup_entry"
create or replace procedure p_tx() as
begin
    start transaction;
    insert into s values (10, 'ten');
    commit;
exception
    when er_dup_entry then
        rollback;
    when others then
        rollback;
        raise;
end

--@ routine-137 | ran | http
create or replace procedure p_tx() as
begin
    start transaction;
    insert into s values (10, 'ten');
    commit;
exception
    when ER_DUP_ENTRY then
        rollback;
    when others then
        rollback;
        raise;
end

--@ routine-040 | ran | http
call p_tx()

--@ routine-041 | ran | http
call p_tx()

--@ routine-042 | ran | http
create or replace procedure p_raise() as
begin
    raise user_exception('stopped on purpose');
end

--@ routine-043 | refused | http | 2242 Unhandled exception Type: ER_USER_RAISE (2242) Message: stopped on purpose Callstack: #0 Line 3 in `dbt_s2_dialect`.`p_raise`
call p_raise()

--@ routine-044 | ran | http
create or replace procedure p_dynamic(t text) as
declare
    n bigint;
begin
    execute immediate concat('select count(*) from ', t) into n;
    execute immediate 'insert into audit values (now(), ''dynamic'')';
    echo select n;
end

--@ routine-045 | ran | http
call p_dynamic('s')

--@ routine-046 | ran | http
create or replace procedure p_nested() as
declare
    x int = 1;
begin
    declare
        y int = 2;
    begin
        x = y;
    exception
        when others then
            x = 0;
    end;
    begin
    end;
end

--@ routine-047 | unsupported | http | 1706 Compilation error in function `dbt_s2_dialect`.`p_calls` near line 4: Feature 'ECHO inside stored procedure as statement' is not supported by SingleStore.
create or replace procedure p_calls() as
begin
    call p_echo();
    echo p_returns();
end

--@ routine-138 | ran | http
create or replace procedure p_calls2() as
declare
    x int;
begin
    call p_echo();
    x = p_returns();
end

--@ routine-048 | ran | http
call p_calls2()

--@ routine-049 | ran | http
create or replace procedure p_session() as
begin
    set @last_call = now();
    truncate table audit;
    create table if not exists scratch_p (a int);
    drop table if exists scratch_p;
end

--@ routine-050 | ran | http
call p_session()

--@ routine-051 | ran | http
create or replace procedure p_authorize() authorize as current_user as begin echo select 1; end

--@ routine-052 | ran | http
create or replace procedure p_definer() definer = current_user as begin echo select 1; end

--@ routine-053 | ran | http
create or replace procedure dbt_s2_dialect.p_qualified() as begin end

--@ routine-054 | refused | http | 1982 Function 'p_empty' already exists
create procedure p_empty() as begin end

--@ routine-055 | syntax | http | 1149 line 1, syntax error at end of input
create procedure p_bad1() as begin

--@ routine-056 | unread | http | 1149 "x" is not a known variable / its twin with ) ( added: 1149 "x" is not a known variable
create procedure p_bad2() as begin x = 1 end

--@ routine-057 | syntax | http | 1149 line 1, incomplete data type declaration at end of input
create procedure p_bad3() as declare x int begin end

--@ routine-058 | syntax | http | 1149 line 1, syntax error at or near ";"
create procedure p_bad4() as begin if 1 then end; end

--@ routine-059 | syntax | http | 1149 line 1, syntax error at or near ";"
create procedure p_bad5() as begin loop end; end

--@ routine-060 | unread | http | 1149 "undeclared_var" is not a known variable / its twin with ) ( added: 1149 "undeclared_var" is not a known variable
create procedure p_bad6() as begin undeclared_var = 1; end

--@ routine-061 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'begin end' at line 1
create procedure p_bad7() begin end

--@ routine-062 | syntax | http | 1064 Compilation error in function `dbt_s2_dialect`.`p_bad8` near line 1: You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'exception'
create procedure p_bad8() as declare e exception; begin raise e; end

--@ routine-063 | syntax | http | 1149 line 1, syntax error at or near "+"
create procedure p_bad9() as declare x int = 1; begin x + = 1; end

--@ routine-064 | unread | http | 1149 RETURN cannot have a parameter in function returning void / its twin with ) ( added: 1149 RETURN cannot have a parameter in function returning void
create procedure p_bad10() as begin return 1; end

--@ routine-065 | ran | http
create procedure p_bad11() returns int as begin end

--@ routine-066 | unsupported | http | 1706 Compilation error in function `dbt_s2_dialect`.`p_bad12` near line 1: Feature 'Non-ECHO SELECT inside stored procedure as statement' is not supported by SingleStore.
create procedure p_bad12() as begin select a from s; end

--@ routine-067 | ran | http
create procedure p_bad13(x int) as begin echo select y; end

--@ routine-068 | unsupported | http | 1706 Compilation error in function `dbt_s2_dialect`.`p_bad14` near line 1: Feature 'SELECT in PL expressions' is not supported by SingleStore.
create procedure p_bad14() as declare x int; begin x = (select 1); end

--@ routine-069 | unread | http | 1149 line 1, duplicate declaration at or near "x" / its twin with ) ( added: 1149 line 1, duplicate declaration at or near "x"
create procedure p_bad15() as begin declare x int; x = 1; end

--@ routine-070 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'language sql as begin end' at line 1
create procedure p_bad16() language sql as begin end

--@ routine-071 | syntax | http | 1149 line 1, syntax error at or near "$$"
create procedure p_bad17() as $$ begin end $$

--@ routine-072 | unread | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'information_schema' / its twin with ) ( added: 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'information_schema'
create procedure information_schema.p() as begin end

--@ routine-073 | unread | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'information_schema' / its twin with ) ( added: 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'information_schema'
create procedure information_schema.p() as begin

--@ routine-139 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'as begin end' at line 1
create procedure information_schema.p( as begin end

--@ routine-074 | ran | http
create function f_double(a int) returns int as
begin
    return a * 2;
end

--@ routine-075 | ran | http
select f_double(a) from s

--@ routine-076 | ran | http
create or replace function f_label(a int not null, b text) returns text not null as
declare
    r text = ifnull(b, '');
begin
    if a > 1 then
        r = concat(r, '!');
    end if;
    return r;
end

--@ routine-077 | ran | http
select f_label(a, b) from s

--@ routine-078 | ran | http
create or replace function f_default(a int default 1) returns int as begin return a; end

--@ routine-079 | ran | http
select f_default()

--@ routine-080 | ran | http
create or replace function f_rows(x int) returns table as return select a, b from s where a >= x

--@ routine-081 | ran | http
select * from f_rows(1)

--@ routine-082 | ran | http
select r.b from f_rows(2) as r

--@ routine-083 | ran | http
create or replace function f_rows2(x int) returns table as return
    select o.id, o.amount from orders o where o.batch_id = x

--@ routine-084 | ran | http
create or replace function f_init(s int) returns int as begin return 0; end

--@ routine-085 | ran | http
create or replace function f_iter(s int, v int) returns int as begin return s + v; end

--@ routine-086 | ran | http
create or replace function f_merge(s1 int, s2 int) returns int as begin return s1 + s2; end

--@ routine-087 | ran | http
create or replace function f_term(s int) returns int as begin return s; end

--@ routine-088 | ran | http
create or replace function f_zero() returns int as begin return 0; end

--@ routine-089 | ran | http
create aggregate agg_sum(int) returns int with state int initialize with f_zero iterate with f_iter merge with f_merge terminate with f_term

--@ routine-090 | ran | http
create or replace aggregate agg_sum(int) returns int
    with state int
    initialize with f_zero
    iterate with f_iter
    merge with f_merge
    terminate with f_term

--@ routine-091 | ran | http
select agg_sum(a) from s

--@ routine-092 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
create aggregate agg_bad(int) returns int with state int

--@ routine-093 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'returns int with state int initialize with f_zero iterate with f_iter merge with' at line 1
create aggregate agg_bad2 returns int with state int initialize with f_zero iterate with f_iter merge with f_merge terminate with f_term

--@ routine-094 | unsupported | http | 1706 Feature 'UDFs without an explicit return type' is not supported by SingleStore.
create function f_bad1(a int) as begin return a; end

--@ routine-095 | ran | http
create function f_bad2(a int) returns int as begin end

--@ routine-096 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'begin return a; end' at line 1
create function f_bad3(a int) returns int begin return a; end

--@ routine-097 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ') returns int as begin return 1; end' at line 1
create function f_bad4(a) returns int as begin return 1; end

--@ routine-098 | unsupported | http | 1706 Compilation error in function `dbt_s2_dialect`.`f_bad5` near line 1: Feature 'SQL statements inside functions' is not supported by SingleStore.
create function f_bad5() returns int as begin echo select 1; return 1; end

--@ routine-099 | unsupported | http | 1706 Compilation error in function `dbt_s2_dialect`.`f_bad6` near line 1: Feature 'SQL statements inside functions' is not supported by SingleStore.
create function f_bad6() returns int as begin insert into s values (99, 'x'); return 1; end

--@ routine-100 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'begin return 1; end' at line 1
create function f_bad7() returns table as begin return 1; end

--@ routine-101 | ran | http
create function f_bad8() returns int deterministic as begin return 1; end

--@ routine-102 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'return 1' at line 1
create function f_bad9() returns int return 1

--@ routine-103 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'language plpgsql as 'begin return 1; end'' at line 1
create function f_bad10() returns int language plpgsql as 'begin return 1; end'

--@ routine-104 | unread | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'information_schema' / its twin with ) ( added: 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'information_schema'
create function information_schema.f() returns int as begin return 1; end

--@ routine-105 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/procedural-sql-reference/create-or-replace-external-function/ | names a place outside the container
create or replace external function ext_score(a int) returns int as remote service 'http://service.example/score' format json

--@ routine-106 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/procedural-sql-reference/create-or-replace-external-function/ | names a place outside the container
create or replace external function ext_rows(a int) returns table(b text) as remote service 'http://service.example/rows' format rowdat_1 link some_link

--@ routine-107 | documented | none | https://docs.singlestore.com/cloud/reference/code-engine-powered-by-wasm/create-function-wasm/ | names a place outside the container
create function wasm_fn as wasm from url 'https://files.example/fn.wasm' with wit from url 'https://files.example/fn.wit'

--@ routine-108 | documented | none | https://docs.singlestore.com/cloud/reference/code-engine-powered-by-wasm/create-function-wasm/ | names a place outside the container
create function wasm_fn as wasm from s3 'bucket/fn.wasm' credentials '{}' config '{}' with wit from s3 'bucket/fn.wit' credentials '{}' config '{}'

--@ routine-109 | documented | none | https://docs.singlestore.com/cloud/reference/code-engine-powered-by-wasm/create-function-wasm/ | brings code from outside (Wasm)
create function wasm_inline as wasm from base64 'AGFzbQEAAAA=' with wit from base64 'AA=='

--@ routine-110 | ran | session temp
create or replace temporary procedure tp() as begin echo select 'temporary'; end

--@ routine-111 | ran | session temp
call tp()

--@ routine-112 | ran | session temp
drop procedure tp

--@ routine-113 | ran | http
do begin echo select 1 as done; end

--@ routine-114 | ran | http
do declare x int = 2; begin echo select x * 2 as four; end

--@ routine-115 | ran | http
do begin insert into audit values (now(), 'from do'); end

--@ routine-116 | ran | http
do begin end

--@ routine-117 | syntax | http | 1149 line 1, syntax error at or near "echo"
do echo select 1

--@ routine-118 | ran | http
echo select 1

--@ routine-119 | unsupported | http | 1706 Feature 'ECHO of stored procedures that do not return scalar expressions' is not supported by SingleStore.
echo p_echo()

--@ routine-120 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
call p_echo

--@ routine-121 | ran | http
call dbt_s2_dialect.p_echo()

--@ routine-122 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'procedure p_echo comment 'x'' at line 1
alter procedure p_echo comment 'x'

--@ routine-123 | ran | http
drop procedure p_empty

--@ routine-124 | ran | http
drop procedure if exists p_empty

--@ routine-125 | refused | http | 1128 Function 'dbt_s2_dialect.p_empty' is not defined
drop procedure p_empty

--@ routine-126 | unsupported | http | 1706 Feature 'Dropping more than one function in a single query' is not supported by SingleStore.
drop procedure if exists p_vars, p_if

--@ routine-127 | ran | http
drop function f_double

--@ routine-128 | ran | http
drop function if exists f_double

--@ routine-129 | ran | http
drop aggregate agg_sum

--@ routine-130 | ran | http
drop aggregate if exists agg_sum

--@ routine-131 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop procedure

--@ routine-132 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
drop function if exists

--@ routine-133 | refused | http | 1049 Unknown database 'information_schema'
drop procedure information_schema.p
