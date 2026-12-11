{{ config(materialized='table') }}

with stg_customers as (
    select * from {{ ref('stg_customers') }}
),

stg_orders as (
    select * from {{ ref('stg_orders') }}
),

o as (
    select customer_id, count(*) as order_count, min(ordered_at) as first_order_at
    from stg_orders
    where status != 'cancelled'
    group by customer_id
),

final as (
    select c.customer_id, c.name as customer_name,
           coalesce(o.order_count, 0) as order_count,
           cast(o.first_order_at as date) as first_order_date,
           case when o.order_count > 10 then 'loyal' else 'new' end as segment,
           current_timestamp() as loaded_at
    from stg_customers as c
    inner join o on o.customer_id = c.customer_id
)

select * from final
