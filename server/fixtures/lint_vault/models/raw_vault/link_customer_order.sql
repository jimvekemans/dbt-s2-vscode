select link_customer_order_hkey, hub_customer_hkey, hub_order_hkey, dv_load_ts from {{ source('raw', 'link_customer_order') }}
