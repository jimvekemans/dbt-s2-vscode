select o.order_id, created_at
from raw.orders o
join raw.refunds r on r.order_id = o.order_id
