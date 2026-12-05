select hub_order_hkey, amount, order_ts from {{ source('raw', 'sat_order') }}
