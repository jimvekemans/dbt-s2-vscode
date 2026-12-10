{{ import_inputs(["stg_customers"]) }}

select c.customer_id, o.order_id
from stg_customers as c
inner join {{ ref('stg_orders') }} as o on o.customer_id = c.customer_id
