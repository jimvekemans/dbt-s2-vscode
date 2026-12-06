with customers as (
    select * from `analytics`.`hub_customer`
    where (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
)
select hub_customer_hkey as hkey, 'customer' as kind from customers
union all
select hub_order_hkey as hkey, 'order' as kind from `analytics`.`sat_order`
