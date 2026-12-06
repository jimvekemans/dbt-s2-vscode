select *
from {{ ref('hub_customer') }}
where dv_load_ts >= '2020-01-01'
