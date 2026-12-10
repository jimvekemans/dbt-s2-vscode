with stg_orders as (
    select * from {{ ref('stg_orders') }}
),

final as (
    select o.order_id, o.amount
    from stg_orders as o
)

select * from final
