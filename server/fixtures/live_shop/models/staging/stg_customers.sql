select
    customer_id,
    name as customer_name,
    region,
    signed_up,
    updated_at
from {{ source('shop', 'raw_customers') }}
