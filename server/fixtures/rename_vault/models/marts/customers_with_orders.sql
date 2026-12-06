with customers as (
    select * from {{ ref('hub_customer') }}
    {{ without_ghost_customer() }}
),
links as (
    select * from {{ ref('link_customer_order') }}
    {{ chunk_where('hub_customer_hkey') }}
)
select
    customers.hub_customer_hkey,
    customers.customer_bk,
    links.hub_order_hkey
from customers
left join links on links.hub_customer_hkey = customers.hub_customer_hkey
