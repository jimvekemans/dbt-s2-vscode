select * from {{ ref('base_left') }} as l join {{ ref('base_third') }} as t on l.id = t.left_ref
