select hub_customer_hkey, customer_name, country_code, segment, dv_load_ts from {{ source('raw', 'sat_customer') }}
