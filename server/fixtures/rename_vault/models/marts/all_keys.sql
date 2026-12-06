with customers as (
    select * from {{ ref('hub_customer') }}
    {{ chunk_where('hub_customer_hkey') }}
)
select hub_customer_hkey as hkey, 'customer' as kind from customers
union all
select hub_order_hkey as hkey, 'order' as kind from {{ ref('sat_order') }}
