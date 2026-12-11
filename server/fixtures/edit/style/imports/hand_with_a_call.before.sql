{{
    import_inputs(
        [
            {"input": "stg_customers"},
        ]
    )
}},

o as (
    select * from {{ ref('stg_orders') }}
),

final as (
    select c.customer_id, o.order_id
    from stg_customers as c
    inner join o on o.customer_id = c.customer_id
)

select * from final
