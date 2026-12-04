select h.hub_customer_hkey, h.customer_bk, n.customer_name_uc
from {{ ref('hub_customer') }} as h
left join {{ ref('stg_customer_names') }} as n on n.hub_customer_hkey = h.hub_customer_hkey
