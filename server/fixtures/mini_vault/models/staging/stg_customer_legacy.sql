{{ config(tags=["on_demand"]) }}
select hub_customer_hkey, customer_bk, legacy_flag
from {{ source('raw', 'customer_legacy') }}
