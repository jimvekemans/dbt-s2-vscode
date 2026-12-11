{{
    import_inputs(
        [
            {"input": "stg_orders"},
        ]
    )
}},

paid as (
    select * from stg_orders where status = 'paid'
),

picked as (
    select order_id, amount from stg_orders
)

select p.order_id, k.amount from paid as p inner join picked as k on k.order_id = p.order_id
