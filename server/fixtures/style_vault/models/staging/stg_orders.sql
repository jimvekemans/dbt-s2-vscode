select order_id, customer_id, status, amount, ordered_at
from {{ source('shop', 'orders') }}
