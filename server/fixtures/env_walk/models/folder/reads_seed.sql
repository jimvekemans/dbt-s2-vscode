select s.id, s.name, p.customer_bk, p.through_var, n.customer_bk as snapped
from {{ ref('s_env') }} as s
cross join {{ ref('props_model') }} as p
cross join {{ ref('snap_env') }} as n
