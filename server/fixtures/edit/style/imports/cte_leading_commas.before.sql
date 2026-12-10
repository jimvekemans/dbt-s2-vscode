with paid as (
    select order_id, customer_id from {{ ref('stg_orders') }}
)

, final as (
    select p.order_id from paid as p
)

select * from final
