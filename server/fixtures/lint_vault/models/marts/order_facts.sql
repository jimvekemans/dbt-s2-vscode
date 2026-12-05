select hub_order_hkey, order_ts, amount
from {{ ref('sat_order') }}
{% if is_incremental() %}
where order_ts > (select max(order_ts) from {{ this }})
{% endif %}
