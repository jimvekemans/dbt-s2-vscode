select
    date(ordered_at) as order_date,
    count(*) as paid_orders,
    sum(amount) as revenue
from {{ ref('paid_orders') }}
group by date(ordered_at)
