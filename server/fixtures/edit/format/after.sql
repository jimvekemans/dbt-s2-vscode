{{
    config(
        materialized="table",
        shard_key=["hub_customer_hkey"],
        full_refresh_strategy="swap",
        chunks=4,
        chunk_output_by="hub_customer_hkey",
    )
}}
-- Orders per customer, one row per customer. The amounts are in the currency of the
-- order and are never converted here.
with
    customers as (
        select * from {{ ref("hub_customer") }} {{ chunk_where("hub_customer_hkey") }}
    ),
    orders as (
        select hub_order_hkey, amount, order_ts
        from {{ ref("sat_order") }}
        where order_ts >= '2020-01-01'
    ),
    links as (select * from {{ ref("link_customer_order") }})
select
    customers.hub_customer_hkey,
    count(*) as order_count,  /* how many */
    sum(orders.amount) as total_amount,
    max(case when orders.amount > 0 then orders.order_ts end) as last_paid_ts
from customers
join links on links.hub_customer_hkey = customers.hub_customer_hkey
left join orders on orders.hub_order_hkey = links.hub_order_hkey
{% if is_incremental() %}
    where orders.order_ts > (select max(last_paid_ts) from {{ this }})
{% endif %}
group by customers.hub_customer_hkey
