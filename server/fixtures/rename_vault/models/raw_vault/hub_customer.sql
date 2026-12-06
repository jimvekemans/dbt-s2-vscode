select hub_customer_hkey, customer_bk, dv_load_ts
from {{ source('raw', 'hub_customer') }}
{% if is_incremental() %}
where hub_customer_hkey not in (select hub_customer_hkey from {{ this }})
{% endif %}
