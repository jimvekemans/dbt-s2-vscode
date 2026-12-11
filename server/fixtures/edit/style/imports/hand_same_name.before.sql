with stg_orders as (
    select * from {{ ref('stg_orders') }}
),

paid as (
    select order_id from stg_orders where status = 'paid'
)

select p.order_id from paid as p
