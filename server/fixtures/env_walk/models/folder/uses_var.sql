select hub_customer_hkey, '{{ var("walk_var") }}' as from_var
from {{ source('raw', 'hub_customer') }}
