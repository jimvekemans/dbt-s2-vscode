with o as (
    select * from {{ ref('stg_orders') }}
),

stg_orders as (
    select * from {{ ref('stg_orders') }}
),

paid as (
    select o.order_id from o inner join stg_orders as s on s.order_id = o.order_id
)

select p.order_id from paid as p
