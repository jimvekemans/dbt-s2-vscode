{{
    import_inputs(
        [
            {"input": "stg_customers"},
            {"input": "stg_orders"},
        ]
    )
}},

final as (
    select c.customer_id, o.order_id
    from stg_customers as c
    inner join stg_orders as o on o.customer_id = c.customer_id
)

select * from final
