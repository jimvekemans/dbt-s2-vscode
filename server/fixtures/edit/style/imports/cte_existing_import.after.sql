with orders_raw as (
    select * from {{ ref('stg_orders') }}
),

paid as (
    select order_id from orders_raw
),

final as (
    select p.order_id from paid as p
)

select * from final
