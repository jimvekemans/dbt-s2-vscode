{{
    import_inputs(
        [
            {"input": "stg_customers"}
        ]
    )
}},

paid as (
    select order_id, customer_id from {{ ref('stg_orders') }}
),

final as (
    select c.customer_id, p.order_id
    from stg_customers as c
    inner join paid as p on p.customer_id = c.customer_id
)

select * from final
