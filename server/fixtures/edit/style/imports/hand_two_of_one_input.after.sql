{{
    import_inputs(
        [
            {"input": "stg_orders"},
        ]
    )
}},

paid as (
    select o.order_id from stg_orders as o inner join stg_orders as s on s.order_id = o.order_id
)

select p.order_id from paid as p
