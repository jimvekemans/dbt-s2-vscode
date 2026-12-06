with customers as (
    select * from {{ ref('hub_customer') }}
    {{ chunk_where('hub_customer_hkey') }}
),
links as (
    select * from {{ ref('link_customer_order') }}
    {{ chunk_where('hub_customer_hkey') }}
),
{{ import_chunked('sat_order', 'hub_order_hkey') }}
select
    customers.hub_customer_hkey,
    sat_order.hub_order_hkey,
    sat_order.amount
from customers
join links on links.hub_customer_hkey = customers.hub_customer_hkey
join sat_order on sat_order.hub_order_hkey = links.hub_order_hkey
