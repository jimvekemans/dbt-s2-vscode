select hub_order_hkey, sum(amount) as amount
from {{ ref('sat_order') }}
group by hub_order_hkey
