select order_id, customer_id, amount
from `raw`.`orders`
where status = 'done'
