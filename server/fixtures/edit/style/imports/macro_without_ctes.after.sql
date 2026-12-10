{{ import_inputs(["stg_customers", {"input": "stg_orders"}]) }}

select c.customer_id, o.order_id
from stg_customers as c
inner join stg_orders as o on o.customer_id = c.customer_id
