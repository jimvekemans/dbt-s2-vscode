with details as (
    select * from {{ ref('sat_customer') }}
    {{ chunk_where('hub_customer_hkey') }}
),
links as (
    select * from {{ ref('link_customer_order') }}
    {{ chunk_where('hub_customer_hkey') }}
),
per_country as (
    select
        details.country_code,
        count(*) as order_count
    from details
    join links on links.hub_customer_hkey = details.hub_customer_hkey
    group by details.country_code
)
select
    country_code,
    order_count,
    rank() over (order by order_count desc) as country_rank
from per_country
order by order_count desc
limit 10
