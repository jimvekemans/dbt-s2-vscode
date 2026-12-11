{{
    import_inputs(
        [
            {"input": "stg_customers"},
            {"input": "stg_orders"},
        ]
    )
}},

open_orders as (
    select customer_id, status, amount
    from stg_orders
    where status != 'cancelled'
),

picked as (
    select c.customer_id, c.name, d.status
    from stg_customers as c
    inner join
    (
        select distinct customer_id, status
        from open_orders
    ) as d
        on d.customer_id = c.customer_id
),

final as (
    select p.customer_id, p.name, p.status
    from picked as p
)

select * from final
