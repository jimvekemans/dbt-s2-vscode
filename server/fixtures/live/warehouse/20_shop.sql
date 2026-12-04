-- Source tables of the live_shop fixture project. Synthetic; filled from customers and orders.
-- The project's YAML is deliberately out of step with these tables:
--   raw_customers          declared in full, plus a column `email` that does not exist here
--   raw_orders             YAML declares order_id, customer_id, amount only
--   raw_payments           YAML declares no columns
--   raw_payments_archive   not in YAML; a macro asks for its columns at compile time
--   raw_regions            declared in YAML, does not exist here

create table if not exists raw_customers (
  customer_id bigint not null,
  name varchar(100),
  region varchar(20),
  signed_up date,
  updated_at datetime(6),
  shard key (customer_id)
);

create table if not exists raw_orders (
  order_id bigint not null,
  customer_id bigint not null,
  amount decimal(18,2),
  status varchar(20),
  ordered_at datetime(6),
  note text,
  sort key (ordered_at),
  shard key (order_id)
);

create table if not exists raw_payments (
  payment_id bigint not null,
  order_id bigint not null,
  paid_amount decimal(18,2),
  method varchar(20),
  paid_at datetime(6),
  shard key (payment_id)
);

create table if not exists raw_payments_archive (
  payment_id bigint not null,
  order_id bigint not null,
  paid_amount decimal(18,2),
  method varchar(20),
  paid_at datetime(6),
  archived_at datetime(6),
  shard key (payment_id)
);

delete from raw_customers;
delete from raw_orders;
delete from raw_payments;
delete from raw_payments_archive;

insert into raw_customers
select customer_id, concat('customer ', customer_id), region, signed_up,
       date_add('2026-01-01', interval customer_id second)
from customers;

insert into raw_orders
select order_id, customer_id, amount,
       elt(1 + order_id % 4, 'new', 'paid', 'shipped', 'cancelled'),
       ordered_at,
       if(order_id % 50 = 0, 'gift', null)
from orders;

insert into raw_payments
select order_id * 10 + 1, order_id, amount,
       elt(1 + order_id % 3, 'card', 'transfer', 'cash'),
       date_add(ordered_at, interval 1 hour)
from orders
where order_id % 4 <> 3;

insert into raw_payments_archive
select payment_id, order_id, paid_amount, method, paid_at, '2026-01-01 00:00:00'
from raw_payments
where payment_id <= 10010;

analyze table raw_customers;
analyze table raw_orders;
analyze table raw_payments;
