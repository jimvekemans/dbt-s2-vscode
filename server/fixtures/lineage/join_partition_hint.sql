select o.order_id, c.segment
from raw.orders o
join with (partition_left = (o.customer_id), partition_right = (c.customer_id))
    raw.customers c on c.customer_no = o.customer_no
where o.status <> 'void'
