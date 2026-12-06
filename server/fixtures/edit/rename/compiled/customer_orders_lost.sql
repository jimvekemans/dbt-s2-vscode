with customers as (
    select * from `analytics`.`hub_customer`
    where (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
),
links as (
    select * from `analytics`.`link_customer_order`
    where (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
),
sat_order as (
    select * from `analytics`.`sat_order`
    where (hub_order_hkey is null or crc32(hub_order_hkey) % 4 = 0) /* dbt_chunk: hub_order_hkey */
)
select
    customers.hub_customer_hkey,
    sat_order.hub_order_hkey,
    sat_order.amount
from customers
join links on links.hub_customer_hkey = customers.hub_customer_hkey
join sat_order on sat_order.hub_order_hkey = links.hub_order_hkey
