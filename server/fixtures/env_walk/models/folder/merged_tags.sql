{{ config(tags=[env_var('S2W_MERGE_SQL')]) }}
select hub_customer_hkey, customer_bk, '{{ model.tags | join(",") }}' as printed_tags
from {{ source('raw', 'hub_customer') }}
