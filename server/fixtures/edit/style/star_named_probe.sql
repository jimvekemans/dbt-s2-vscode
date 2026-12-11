with stg_orders as (
    select * from {{ ref('stg_orders') }}
),

recent as (
    select order_id, customer_id, status, amount
    from stg_orders
    where order_id >= 10
),

final as (
    select
        customer_id,
        sum(if(status = 'open', amount, 0)) as open_amount
    from recent
    group by customer_id
)

select * from final
