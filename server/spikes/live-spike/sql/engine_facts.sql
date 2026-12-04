-- Read-only engine facts for gates 4 and 5. Run as the SELECT-only user with --force --verbose --comments.
use dbt_s2_fixture;

-- gate 5: shapes that statement resolution produces
select * from (with a as (select 1 as x) select * from a) as s2_preview limit 5;
with outer_cte as (with inner_cte as (select 1 as x) select * from inner_cte) select * from outer_cte;
select * from (with a as (select with (materialize = off) customer_id from customers) select count(*) as n from a) as s2_preview limit 5;
with outer_cte as (with inner_cte as (select with (materialize = off) customer_id from customers) select count(*) as n from inner_cte) select * from outer_cte;
with recursive r (n) as (select 1 union all select n + 1 from r where n < 5) select * from r;
select * from (with recursive r (n) as (select 1 union all select n + 1 from r where n < 5) select * from r) as s2_preview limit 3;
with outer_cte as (with recursive r (n) as (select 1 union all select n + 1 from r where n < 5) select * from r) select count(*) as n from outer_cte;
select * from (select customer_id from customers order by customer_id desc) as s2_preview limit 3;
select * from (select customer_id from customers union all select order_id from orders) as s2_preview limit 3;
select * from (select 1 as a, 2 as a) as s2_preview limit 1;
select * from (select c.customer_id, o.customer_id from customers c join orders o on o.customer_id = c.customer_id) as s2_preview limit 1;
with c as (select 1 as a, 2 as a) select 1 as one from c;
with c as (select 1 as a, 2 as a) select * from c;
select 1 as a, 2 as a;

-- gate 4: comments and string rules
select 1 /*! + 1 */ as executable_comment;
select 1 /*!99999 + 1 */ as versioned_comment;
select 1 /* + 1 */ as plain_comment;
set session sql_mode = 'ANSI_QUOTES';
select @@sql_mode;
select "abc" as c;
set session sql_mode = 'NO_BACKSLASH_ESCAPES';
select @@sql_mode;
select 'a\' as c;
set session sql_mode = 'STRICT_ALL_TABLES';
select @@sql_mode;
select 'a\'b' as c;
with recursive r (n) as (select 1 union all select n + 1 from r where n < 5) select * from r;
with recursive r as (select 1 as n union all select n + 1 from r where n < 5) select * from r;
with recursive r as (select customer_id as n from customers where customer_id = 1 union all select n + 1 from r where n < 5) select * from r;
select * from (with recursive r as (select 1 as n union all select n + 1 from r where n < 5) select * from r) as s2_preview limit 3;
with outer_cte as (with recursive r as (select 1 as n union all select n + 1 from r where n < 5) select * from r) select count(*) as n from outer_cte;
set session sql_mode = 'NO_BACKSLASH_ESCAPES';
select @@sql_mode, length('a\\b') as len_3_means_backslash_escapes;
set session sql_mode = 'STRICT_ALL_TABLES,NO_BACKSLASH_ESCAPES';
select @@sql_mode;
set session sql_mode = 'PIPES_AS_CONCAT';
select @@sql_mode, 'a' || 'b' as pipes;
set session sql_mode = 'ANSI';
select @@sql_mode;
select * from (with recursive r as (select customer_id as n from customers where customer_id = 1 union all select n + 1 from r where n < 5) select * from r) as s2_preview limit 3;
with outer_cte as (with recursive r as (select customer_id as n from customers where customer_id = 1 union all select n + 1 from r where n < 5) select * from r) select count(*) as n from outer_cte;
with recursive r as (select customer_id as n from customers where customer_id = 1 union all select n + 1 from r where n < 5), plain as (select max(n) as m from r) select * from plain;
with recursive r as (select customer_id as n from customers where customer_id = 1 union all select n + 1 from r where n < 5) select * from r order by n desc limit 2;
