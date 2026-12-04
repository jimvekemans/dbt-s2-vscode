select hub_customer_hkey, sum(amount) as total_amount
from {{ ref('fct_orders') }}
group by hub_customer_hkey
