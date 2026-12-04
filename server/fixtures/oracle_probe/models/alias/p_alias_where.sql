select qty * 10 as id, id as real_id, qty * 2 as dbl
from {{ ref('base_left') }}
where id > 1 and dbl > 2
