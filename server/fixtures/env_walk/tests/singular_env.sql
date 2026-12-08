{{ config(tags=[env_var('S2W_TEST_TAG')], severity='warn') }}
select hub_customer_hkey
from {{ ref('props_model') }}
where customer_bk = '{{ env_var("S2W_TEST_SQL") }}'
