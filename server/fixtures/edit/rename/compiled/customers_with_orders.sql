with customers as (
    select * from `analytics`.`hub_customer`
    where hub_customer_hkey <> '00000000000000000000000000000000'
),
links as (
    select * from `analytics`.`link_customer_order`
    where (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
)
select
    customers.hub_customer_hkey,
    customers.customer_bk,
    links.hub_order_hkey
from customers
left join links on links.hub_customer_hkey = customers.hub_customer_hkey
