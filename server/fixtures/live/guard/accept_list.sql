-- Statements the read-only guard must accept. All names are synthetic.
--
-- One entry per "--@" line:   --@ accept | <what the entry shows>
-- The entry's text is everything up to the next "--@" line, without leading and trailing blank lines.
-- A line "--= <text>" inside an entry gives the text that is sent when it differs from the entry's
-- text; it is not part of the entry's text.
-- "<U+000D>" in an entry stands for that one character (a carriage return here).

--@ accept | the simplest select
select 1

--@ accept | a trailing semicolon is not sent
select 1;
--= select 1

--@ accept | a trailing semicolon and a trailing comment are not sent
select 1 ;
-- done
--= select 1

--@ accept | a leading comment is not sent, a comment inside the statement is
-- model: orders_by_region
select /* keep me */ 1
--= select /* keep me */ 1

--@ accept | ctes, a union, order and limit
with a as (select customer_id, region from customers),
     b as (select customer_id from a where region = 'region_1'
           union all
           select customer_id from a where region = 'region_2')
select * from b order by customer_id limit 5

--@ accept | text that looks like statements, inside strings
select 'a; drop table orders' as s, "into outfile '/tmp/x'" as t, 'for update' as u

--@ accept | a semicolon and keywords inside comments
select /* ; delete from orders */ 1 -- ; drop table orders
--= select /* ; delete from orders */ 1

--@ accept | quoted identifiers named like statements
select `insert`, `delete` from `update` where `drop` = 1

--@ accept | casts and json paths
select amount :> bigint, ordered_at !:> date, payload::customer::$name, payload::%amount from orders

--@ accept | the no-materialize hint
with c as (select with (materialize = off) customer_id from customers) select count(*) from c

--@ accept | a trailing option
select * from orders o join customers c on c.customer_id = o.customer_id option (materialize_ctes = 'OFF')

--@ accept | a recursive cte
with recursive r as (
  select customer_id as n from customers where customer_id = 1
  union all
  select n + 1 from r where n < 5
)
select * from r

--@ accept | set operations in parentheses
(select order_id from orders) union (select customer_id from customers) order by 1 limit 3

--@ accept | a window function
select customer_id, row_number() over (partition by region order by signed_up desc) as rn from customers

--@ accept | a with clause inside a derived table
select * from (with a as (select 1 as x) select * from a) as s

--@ accept | subqueries in the select list and the where clause
select customer_id, (select count(*) from orders o where o.customer_id = c.customer_id) as n
from customers c
where exists (select 1 from orders o where o.customer_id = c.customer_id)

--@ accept | function calls
select sleep(0), now(), connection_id()

--@ accept | a user variable that is only read
select * from orders where ordered_at > @cutoff

--@ accept | a double-quoted string with an escaped quote: one string here, but not under ANSI_QUOTES, which is why a session with that mode is refused
select "a\" into outfile '/tmp/x' -- " as s

--@ accept | comments after two dashes and a tab, and after a hash
select 1 --<U+0009>note
, 2 # note
from dual

--@ accept | lines that end in a carriage return and a line feed
select 1 -- note<U+000D>
from dual<U+000D>
where 1 = 1

--@ accept | plain hex and bit strings
select x'4142' as letters, b'0101' as bits

--@ accept | names made of dollar signs, as SingleStore reads them
select $$.x from (select 1 as x) as $$

--@ accept | escaped and doubled quotes
select 'it''s', 'it\'s', "say ""hi""", "say \"hi\"", `a``b` from dual

--@ accept | letters outside ASCII in a string, a name and a comment
select 'café' as naam, één -- geïmporteerd
from dual

--@ accept | a subscript after a cast to an array whose elements may be null
select (split(region, '-') :> array(text null))[0] as first_part from customers

--@ accept | MOD as an operator
select order_id mod 7 as bucket from orders

--@ accept | END as a column alias after CASE ... END
select case when amount > 0 then 'paid' end end from orders

--@ accept | a word before a string: a column and its alias, not a typed literal
select date '2026-01-01' from t

--@ accept | _binary before a string stays an introducer
select _binary 'x' from t

--@ accept | n and a character set name before a string: a column and its alias
select n'x', _utf8mb4'y' from t
