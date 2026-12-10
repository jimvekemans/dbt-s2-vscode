select customer_id, name, country_code
from {{ source('shop', 'customers') }}
