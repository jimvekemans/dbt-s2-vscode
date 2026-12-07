select hub_customer_hkey, eph_value as copied_value
from {{ ref('eph_env') }}
