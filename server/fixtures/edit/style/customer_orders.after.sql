{{ config(materialized='table') }}

select c.customer_id, c.name as customer_name,
       coalesce(o.order_count, 0) as order_count,
       o.first_order_at :> date as first_order_date,
       case when o.order_count > 10 then 'loyal' else 'new' end as segment,
       current_timestamp() as loaded_at
from {{ ref('stg_customers') }} as c
inner join (
    select customer_id, count(*) as order_count, min(ordered_at) as first_order_at
    from {{ ref('stg_orders') }}
    where status != 'cancelled'
    group by customer_id
) as o on o.customer_id = c.customer_id
