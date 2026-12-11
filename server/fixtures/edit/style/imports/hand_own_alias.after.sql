{{
    import_inputs(
        [
            {"input": "stg_orders"},
        ]
    )
}}

select x.order_id from stg_orders as x
