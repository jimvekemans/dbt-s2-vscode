{{ config(materialized='table') }}

{{
    import_inputs(
        [
            {"input": "stg_customers"},
            {"input": "stg_orders"},
            {"input": "orders", "source": "shop"},
        ]
    )
}},

paid as (
    select order_id, customer_id
    from stg_orders
    where status = 'paid'
),

shipped as (
    select order_id
    from orders
    where status = 'shipped'
),

final as (
    select c.customer_id, p.order_id, s.order_id as shipped_id
    from stg_customers as c
    inner join paid as p on p.customer_id = c.customer_id
    left join shipped as s on s.order_id = p.order_id
)

select * from final
