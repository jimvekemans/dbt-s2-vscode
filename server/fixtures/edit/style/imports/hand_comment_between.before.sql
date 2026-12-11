with o as (
    select * from {{ ref('stg_orders') }}
),

-- the customers we keep
kept as (
    select customer_id, name
    from {{ ref('stg_customers') }}
    where country_code = 'BE'
),

final as (
    select kept.customer_id, kept.name, count(*) as order_count
    from o
    inner join kept
        on kept.customer_id = o.customer_id
    group by kept.customer_id, kept.name
)

select * from final
