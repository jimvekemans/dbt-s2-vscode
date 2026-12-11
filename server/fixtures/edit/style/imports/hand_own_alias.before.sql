with o as (
    select * from {{ ref('stg_orders') }}
)

select x.order_id from o as x
