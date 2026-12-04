select
    c.region,
    count(*) as orders,
    sum(o.amount) as amount
from {{ ref('stg_customers') }} c
join {{ ref('stg_orders') }} o on o.customer_id = c.customer_id
group by c.region
