select hub_order_hkey, amount, order_ts from {{ ref('sat_order') }}
