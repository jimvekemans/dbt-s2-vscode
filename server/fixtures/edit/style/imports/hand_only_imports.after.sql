{{
    import_inputs(
        [
            {"input": "stg_orders"},
            {"input": "stg_customers"},
        ]
    )
}}

select o.order_id, c.name
from stg_orders as o
inner join stg_customers as c on c.customer_id = o.customer_id
