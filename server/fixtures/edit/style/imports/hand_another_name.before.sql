with o as (
    select * from {{ ref('stg_orders') }}
),

stg_customers as (
    select * from {{ ref('stg_customers') }}
),

final as (
    select stg_customers.customer_id, count(*) as order_count
    from o
    inner join stg_customers
        on stg_customers.customer_id = o.customer_id
    group by stg_customers.customer_id
)

select * from final
