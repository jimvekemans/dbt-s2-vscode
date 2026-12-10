{# Migrated from: legacy/customer_orders.sql #}
{{ config(materialized='table') }}

select c.customer_id, c.name customer_name,
       nvl(o.order_count, 0) order_count,
       cast(o.first_order_at as date) first_order_date,
       if(o.order_count > 10, 'loyal', 'new') segment,
       now() loaded_at
from {{ ref('stg_customers') }} c
join (
    select customer_id, count(*) order_count, min(ordered_at) first_order_at
    from {{ ref('stg_orders') }}
    where status <> 'cancelled'
    group by customer_id
) o on o.customer_id = c.customer_id
