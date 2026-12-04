{{ import_dependencies(['hub_customer', 'raw.sat_customer_details']) }}
select
    s.hub_customer_hkey,
    s.customer_name,
    s.customer_email,
    s.dv_cdc_ts,
    {{ row_rank('s.hub_customer_hkey', 's.dv_cdc_ts') }} as rn
from sat_customer_details as s
join hub_customer as h on h.hub_customer_hkey = s.hub_customer_hkey
