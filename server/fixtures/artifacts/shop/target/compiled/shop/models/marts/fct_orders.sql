with __dbt__cte__customer_names as (
select id as customer_id, upper(name) as customer_name
from `raw`.`customers`
)
select o.order_id, o.amount, c.customer_name
from `analytics`.`stg_orders` as o
join __dbt__cte__customer_names as c on c.customer_id = o.customer_id
where o.order_id > (select max(order_id) from `analytics`.`fct_orders`)
