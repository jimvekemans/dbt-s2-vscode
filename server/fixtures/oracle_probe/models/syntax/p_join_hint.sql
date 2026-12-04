select l.id, r.label, l.qty
from {{ ref('base_left') }} as l
join with (partition_left = (l.id), partition_right = (r.left_id)) {{ ref('base_right') }} as r
    on l.id = r.left_id
