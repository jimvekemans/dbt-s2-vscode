{{
    import_inputs(
        [
            {"input": "stg_orders"},
            {"input": "stg_customers"},
        ]
    )
}},

final as (
    select stg_customers.customer_id, count(*) as order_count
    from stg_orders as o
    inner join stg_customers
        on stg_customers.customer_id = o.customer_id
    group by stg_customers.customer_id
)

select * from final
