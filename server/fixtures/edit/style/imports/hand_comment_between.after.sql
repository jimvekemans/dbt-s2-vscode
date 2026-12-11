{{
    import_inputs(
        [
            {"input": "stg_orders"},
            {"input": "stg_customers"},
        ]
    )
}},

-- the customers we keep
kept as (
    select customer_id, name
    from stg_customers
    where country_code = 'BE'
),

final as (
    select kept.customer_id, kept.name, count(*) as order_count
    from stg_orders as o
    inner join kept
        on kept.customer_id = o.customer_id
    group by kept.customer_id, kept.name
)

select * from final
