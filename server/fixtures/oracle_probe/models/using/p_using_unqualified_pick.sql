select code, label, id from {{ ref('base_left') }} as l join {{ ref('base_right') }} as r using (id, code, qty)
