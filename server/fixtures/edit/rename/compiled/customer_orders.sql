with customers as (
    select * from `analytics`.`hub_customer`
    where (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
),
details as (
    select * from `analytics`.`sat_customer`
    where (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
),
links as (
    select * from `analytics`.`link_customer_order`
    where dv_load_ts >= '2020-01-01'
    and (hub_customer_hkey is null or crc32(hub_customer_hkey) % 4 = 0) /* dbt_chunk: hub_customer_hkey */
),
orders as (
    select * from `analytics`.`sat_order`
),
countries as (
    select * from `analytics`.`ref_country`
),
joined as (
    select
        customers.hub_customer_hkey,
        customers.customer_bk,
        details.customer_name,
        countries.country_name,
        orders.amount,
        orders.order_ts,
        row_number() over (
            partition by customers.hub_customer_hkey
            order by orders.order_ts desc
        ) as order_rank
    from customers
    join details on details.hub_customer_hkey = customers.hub_customer_hkey
    join links on links.hub_customer_hkey = customers.hub_customer_hkey
    join orders on orders.hub_order_hkey = links.hub_order_hkey
    left join countries on countries.country_code = details.country_code
)
select
    hub_customer_hkey,
    customer_bk,
    customer_name,
    country_name,
    count(*) as order_count,
    sum(amount) as total_amount,
    max(case when order_rank = 1 then order_ts end) as last_order_ts
from joined
group by hub_customer_hkey, customer_bk, customer_name, country_name
