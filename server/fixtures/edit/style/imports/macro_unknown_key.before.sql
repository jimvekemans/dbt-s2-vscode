{{
    import_inputs(
        [
            {"input": "stg_orders", "alias": "ords"},
        ]
    )
}},

paid as (
    select order_id from {{ ref('stg_orders') }} where status = 'paid'
),

final as (
    select p.order_id from paid as p
)

select * from final
