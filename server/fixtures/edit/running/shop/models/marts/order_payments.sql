with orders as (
    select order_id, customer_id, amount, ordered_at
    from {{ ref('stg_orders') }}
),

payments as (
    select order_id, paid_amount, paid_at
    from {{ ref('stg_payments') }}
),

paid as (
    select
        order_id,
        sum(paid_amount) as paid_amount,
        max(paid_at) as last_paid_at
    from payments
    group by order_id
)

select
    o.order_id,
    o.customer_id,
    o.ordered_at,
    o.amount,
    coalesce(p.paid_amount, 0) as paid_amount,
    o.amount - coalesce(p.paid_amount, 0) as open_amount,
    p.last_paid_at
from orders o
left join paid p on p.order_id = o.order_id
