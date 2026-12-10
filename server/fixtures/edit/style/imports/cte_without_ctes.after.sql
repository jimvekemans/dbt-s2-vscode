with stg_orders as (
    select * from {{ ref('stg_orders') }}
),

stg_customers as (
    select * from {{ ref('stg_customers') }}
)

select o.order_id, c.name
from stg_orders as o
inner join stg_customers as c on c.customer_id = o.customer_id
