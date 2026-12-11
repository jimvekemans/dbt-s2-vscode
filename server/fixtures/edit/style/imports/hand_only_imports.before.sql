with orders as (
    select * from {{ ref('stg_orders') }}
),

customers as (
    select * from {{ ref('stg_customers') }}
)

select o.order_id, c.name
from orders as o
inner join customers as c on c.customer_id = o.customer_id
