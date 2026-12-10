select
    o.order_id,
    {% if target.name == 'dev' %}
    nvl(o.amount, 0) as amount,
    {% else %}
    ifnull(o.amount, 0) as amount,
    {% endif %}
    {{ upper_status('o.status') }} as status_upper,
    ifnull(o.customer_id, 0) as customer_id
from {{ ref('stg_orders') }} as o
where o.status <> 'cancelled'
