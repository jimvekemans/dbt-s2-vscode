select hub_customer_hkey, '{{ env_var("S2W_ANALYSIS") }}' as a
from {{ ref('props_model') }}
