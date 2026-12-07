{{ config(materialized='ephemeral') }}
select hub_customer_hkey, '{{ env_var("S2W_EPH") }}' as eph_value
from {{ source('raw', 'hub_customer') }}
