{{ config(materialized='ephemeral') }}
select hub_customer_hkey, upper(customer_name) as customer_name_uc
from {{ ref('sat_customer_details') }}
where rn = 1
