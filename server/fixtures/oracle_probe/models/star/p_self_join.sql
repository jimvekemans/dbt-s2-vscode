select a.*, b.code as previous_code, b.ID as Previous_ID
from {{ ref('base_left') }} as a
join {{ ref('base_left') }} as b on a.id = b.id + 1
