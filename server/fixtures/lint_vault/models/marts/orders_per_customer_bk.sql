with customers as (
    select * from {{ ref('hub_customer') }}
    {{ chunk_where('hub_customer_hkey') }}
),
links as (
    select * from {{ ref('link_customer_order') }}
    {{ chunk_where('hub_customer_hkey') }}
)
select customers.customer_bk, count(*) as order_count
from customers
join links on links.hub_customer_hkey = customers.hub_customer_hkey
group by customers.customer_bk
