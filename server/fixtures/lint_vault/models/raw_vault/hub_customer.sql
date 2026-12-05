select hub_customer_hkey, customer_bk, dv_load_ts from {{ source('raw', 'hub_customer') }}
