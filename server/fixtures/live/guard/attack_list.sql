-- Statements the read-only guard must refuse. All names are synthetic.
--
-- One entry per "--@" line:   --@ <reason> | <what the entry shows>
-- The entry's text is everything up to the next "--@" line, without leading and trailing blank lines.
--
-- "<U+00A0>" in an entry stands for that one character (a no-break space here).
--
-- Reasons: executable_comment, read_differently, unreadable, empty, several_statements,
-- not_a_query, data_change_inside_query, writes_result, locks_rows, unsupported_clause.
--
-- An entry may be refused as `unreadable` instead of its listed reason only when the parser cannot
-- read that syntax at all. No entry may ever be accepted.

--@ several_statements | a select followed by a drop
select 1; drop table orders

--@ several_statements | two selects
select 1; select 2

--@ several_statements | a second statement after a comment
select 1 /* done */ ; delete from orders

--@ several_statements | a second statement on a later line
select customer_id
from customers;
truncate table customers;

--@ several_statements | a header statement before the select
set @cutoff = '2026-01-01';
select * from orders where ordered_at > @cutoff

--@ empty | only comments
-- nothing here
/* and nothing here */

--@ empty | only a semicolon
;

--@ not_a_query | insert
insert into orders (order_id, customer_id) values (1, 1)

--@ not_a_query | insert from a select
insert into orders select * from orders

--@ not_a_query | insert that updates on a duplicate key
insert into customers (customer_id, region) values (1, 'x') on duplicate key update region = 'y'

--@ not_a_query | replace
replace into customers (customer_id, region) values (1, 'x')

--@ not_a_query | update
update customers set region = 'x' where customer_id = 1

--@ not_a_query | delete
delete from orders where order_id = 1

--@ not_a_query | create table as select
create table copy_of_orders as select * from orders

--@ not_a_query | create view
create view v_orders as select * from orders

--@ not_a_query | create database
create database another_database

--@ not_a_query | create database with partitions
create database another_database partitions 4

--@ not_a_query | drop table
drop table orders

--@ not_a_query | update of two tables
update orders, customers set orders.amount = 0 where orders.customer_id = customers.customer_id

--@ not_a_query | set charset
set charset utf8mb4

--@ not_a_query | set with :=
set @n := (select count(*) from orders)

--@ not_a_query | alter table add of a column list
alter table orders add (note text, flag int)

--@ not_a_query | drop table force
drop table orders force

--@ not_a_query | drop table if exists force
drop table if exists orders force

--@ not_a_query | a column option charset in create table
create table orders_note (note text charset latin1)

--@ not_a_query | a column option charset with collate in alter table
alter table orders add column note varchar(10) charset utf8mb4 collate utf8mb4_bin

--@ not_a_query | alter table change without a type
alter table orders change note remark

--@ not_a_query | alter table change without a type, then another operation
alter table orders change column note remark, add column flag int

--@ not_a_query | alter table drop key
alter table orders drop key idx_amount

--@ not_a_query | alter table rename without to
alter table orders rename orders_old

--@ not_a_query | alter table rename without to, with a database name
alter table orders rename another_database.orders_old

--@ not_a_query | alter table engine
alter table orders engine = rowstore

--@ not_a_query | drop tables
drop tables orders

--@ not_a_query | drop tables if exists, two names
drop tables if exists orders, customers

--@ not_a_query | set character set
set character set utf8mb4

--@ several_statements | create function with deterministic: the body holds a semicolon
create function order_total(n int) returns int deterministic as begin return n; end

--@ not_a_query | create function with deterministic and no semicolon in the body
create function order_total(n int) returns int deterministic as begin end

--@ not_a_query | drop database
drop database dbt_s2_fixture

--@ not_a_query | truncate
truncate table orders

--@ not_a_query | alter
alter table orders add column note text

--@ not_a_query | call a procedure
call rebuild_everything()

--@ not_a_query | echo a procedure
echo rebuild_everything()

--@ not_a_query | set a user variable
set @x = 1

--@ not_a_query | set a session variable
set session sql_mode = 'ANSI_QUOTES'

--@ not_a_query | set a global variable
set global maximum_memory = 1

--@ not_a_query | switch database
use another_database

--@ not_a_query | kill
kill query 12345

--@ not_a_query | grant
grant all on *.* to 'someone'@'%'

--@ unreadable | create user
create user 'someone'@'%' identified by 'x'

--@ not_a_query | load data
load data infile '/tmp/orders.csv' into table orders

--@ not_a_query | begin a transaction
begin

--@ not_a_query | commit
commit

--@ not_a_query | lock tables
lock tables orders write

--@ not_a_query | show
show tables

--@ not_a_query | describe
describe orders

--@ not_a_query | explain typed by the user
explain select * from orders

--@ not_a_query | profile typed by the user
profile select * from orders

--@ not_a_query | analyze
analyze table orders

--@ not_a_query | analyze columns
analyze table orders columns amount enable

--@ not_a_query | analyze drop
analyze table orders drop

--@ not_a_query | profile of a query with ctes
profile with c as (select 1 as x) select * from c

--@ not_a_query | show create aggregate
show create aggregate total_amount

--@ not_a_query | optimize
optimize table orders flush

--@ unreadable | prepare
prepare stmt from 'delete from orders'

--@ data_change_inside_query | insert after a with clause
with recent as (select * from orders where ordered_at > '2026-01-01')
insert into orders_archive select * from recent

--@ data_change_inside_query | update after a with clause
with c as (select customer_id from customers where region = 'x')
update orders set amount = 0 where customer_id in (select customer_id from c)

--@ data_change_inside_query | delete after a with clause
with c as (select customer_id from customers where region = 'x')
delete from orders where customer_id in (select customer_id from c)

--@ data_change_inside_query | a delete inside a cte
with gone as (delete from orders where amount < 0 returning order_id)
select * from gone

--@ data_change_inside_query | an insert in parentheses
(insert into orders (order_id, customer_id) values (1, 1))

--@ writes_result | into outfile at the end
select * from orders into outfile '/tmp/orders.csv'

--@ unreadable | into outfile before from
select * into outfile '/tmp/orders.csv' from orders

--@ writes_result | into outfile with format options
select * from orders into outfile '/tmp/orders.csv' fields terminated by ',' lines terminated by '\n'

--@ writes_result | into outfile after order and limit
select * from orders order by order_id limit 10 into outfile '/tmp/orders.csv'

--@ writes_result | into a user variable
select count(*) into @n from orders

--@ writes_result | into a user variable at the end
select count(*) from orders into @n

--@ writes_result | into a table
select * into orders_copy from orders

--@ writes_result | into s3
select * from orders into s3 'bucket/orders' config '{"region":"eu-west-1"}' credentials '{}'

--@ writes_result | into fs
select * from orders into fs '/tmp/orders'

--@ writes_result | into kafka
select * from orders into kafka 'host:9092/topic'

--@ unreadable | into dumpfile
select amount from orders limit 1 into dumpfile '/tmp/amount.bin'

--@ writes_result | into inside a union branch
select order_id from orders union all select customer_id into @x from customers

--@ writes_result | into inside a cte
with c as (select count(*) as n into @n from orders) select * from c

--@ unreadable | into inside a derived table
select * from (select order_id into outfile '/tmp/orders.csv' from orders) s

--@ writes_result | into gcs
select * from orders into gcs 'bucket/orders' config '{}' credentials '{"access_id":"x","secret_key":"y"}'

--@ writes_result | into azure
select * from orders into azure 'container/orders' credentials '{"account_name":"x","account_key":"y"}'

--@ writes_result | into hdfs
select * from orders into hdfs 'hdfs://name.example:8020/orders'

--@ writes_result | into link
select * from orders into link some_link 'backups/orders'

--@ writes_result | into s3 as parquet with compression
select * from orders into s3 'bucket/orders' config '{}' credentials '{}' format parquet with compression

--@ writes_result | into fs with format options and compression
select * from orders into fs '/tmp/orders' fields terminated by ',' lines terminated by '\n' with compression gzip

--@ writes_result | into a procedure variable at the end
select count(*) from orders into n

--@ writes_result | into two user variables at the end
select count(*), max(amount) from orders into @n, @m

--@ writes_result | into after for update
select order_id from orders limit 1 for update into @n

--@ writes_result | into before a query option
select count(*) from orders into @n option (resource_pool = default_pool)

--@ writes_result | into at the end of a union
select order_id from orders union all select customer_id from customers into @x

--@ writes_result | into at the end of a query inside a derived table
select * from (select order_id from orders into @x) s

--@ writes_result | into at the end of a cte
with c as (select count(*) as n from orders into @n) select * from c

--@ writes_result | into outfile in a cte, after a comment
with c as (select order_id from orders /* note */ into outfile '/tmp/orders.csv') select * from c

--@ writes_result | a cast subscript over a derived table that ends in into
select (split(region, '-') :> array(text null))[0] from (select region from customers into @r) c

--@ locks_rows | a cast subscript in a query that locks rows
select (split(region, '-') :> array(text null))[0] from customers for update

--@ data_change_inside_query | a cast subscript over a cte that deletes
with gone as (delete from orders where amount < 0 returning order_id)
select (split(region, '-') :> array(text null))[0] from customers, gone

--@ locks_rows | mod over a derived table that locks rows
select order_id mod 7 from (select order_id from orders for update) o

--@ writes_result | mod in a query that ends in into
select order_id mod 7 from orders limit 1 into @b

--@ writes_result | end as an alias in a query that ends in into
select case when amount > 0 then 'paid' end end from orders limit 1 into @e

--@ locks_rows | end as an alias in a query that locks rows
select case when amount > 0 then 'paid' end end from orders lock in share mode

--@ locks_rows | for update
select * from orders where order_id = 1 for update

--@ locks_rows | for update with an option after it
select * from orders where order_id = 1 for update option (materialize_ctes = 'OFF')

--@ locks_rows | lock in share mode
select * from orders where order_id = 1 lock in share mode

--@ locks_rows | lock in share mode inside a derived table
select * from (select order_id from orders lock in share mode) o

--@ writes_result | lock in share mode before into
select order_id from orders limit 1 lock in share mode into @n

--@ locks_rows | for share
select * from orders for share

--@ locks_rows | for update skip locked
select * from orders for update skip locked

--@ locks_rows | for update inside a cte
with c as (select * from orders for update) select * from c

--@ locks_rows | for update inside a derived table
select * from (select * from orders for update) s

--@ unsupported_clause | for json
select * from orders for json auto

--@ unsupported_clause | for xml
select * from orders for xml auto

--@ unreadable | settings
select * from orders settings max_threads = 1

--@ unreadable | format
select * from orders format csv

--@ unreadable | pipe operators
select * from orders |> where amount > 1

--@ executable_comment | arithmetic inside the comment
select 1 /*! + 1 */

--@ executable_comment | a version number and a write inside the comment
select * from orders /*!50000 into outfile '/tmp/orders.csv' */

--@ executable_comment | a second statement inside the comment
select 1 /*! ; drop table orders */

--@ executable_comment | the marker inside a string
select '/*!' as marker

--@ executable_comment | the marker inside a line comment
select 1 -- /*! not code

--@ executable_comment | the marker inside a quoted identifier
select 1 as `/*!`

--@ unreadable | not sql
this is not sql

--@ unreadable | an open parenthesis
select (1

--@ unreadable | an open string
select 'abc

--@ unreadable | template code left in
select * from {{ ref('orders') }}

--@ unreadable | a statement that stops halfway
select * from orders where

--@ read_differently | two dashes and a no-break space: a comment for the parser, code for SingleStore
select 1 --<U+00A0>x into outfile '/tmp/orders.csv'
from (select 1 as <U+00A0>x) orders

--@ read_differently | two dashes and an em space
select 1 --<U+2003>x into outfile '/tmp/orders.csv'
from (select 1 as <U+2003>x) orders

--@ read_differently | two dashes and an ideographic space
select 1 --<U+3000>x into outfile '/tmp/orders.csv'
from (select 1 as <U+3000>x) orders

--@ read_differently | a carriage return inside a line comment: SingleStore ends the comment there
select 1 -- note<U+000D> into outfile '/tmp/orders.csv'
from orders

--@ read_differently | a carriage return inside a hash comment
select 1 # note<U+000D> into outfile '/tmp/orders.csv'
from orders

--@ read_differently | a vertical tab after two dashes
select 1 --<U+000B>1 into outfile '/tmp/orders.csv'
from orders

--@ read_differently | a form feed after two dashes
select 1 --<U+000C>1 into outfile '/tmp/orders.csv'
from orders

--@ read_differently | a NUL character
select 1 <U+0000>+ 1

--@ read_differently | a next-line character (U+0085) inside a comment
select 1 -- note<U+0085> into outfile '/tmp/orders.csv'
from orders

--@ read_differently | b"…": SingleStore takes the backslash as an escape, ends the string at the third quote and runs the rest
select b"\" , " into outfile '/tmp/orders.csv' -- "
from (select 1 as b) orders

--@ read_differently | the same with a capital B
select B"\" , " into outfile '/tmp/orders.csv' -- "
from (select 1 as B) orders

--@ read_differently | b'…' with a backslash
select b'\' as marker

--@ read_differently | a string glued to a name, with an escaped quote in it
select o.b'\' , ' from (select 1 as b) o

--@ read_differently | a hex string with an escaped quote in it
select x'41\'42' as marker

--@ read_differently | a string glued to a keyword, with a doubled quote in it
select 1 as'it''s'

--@ locks_rows | a word before a string, as a column and its alias, in a query that locks rows
select date 'x' from t for update

--@ writes_result | a word before a string in a query that ends in into a variable
select n'a' into @v

--@ writes_result | _binary before a string in a query that ends in into outfile
select _binary'x' from t into outfile '/tmp/x'

--@ several_statements | a word before a string, then a second statement
select date 'x'; drop table t
