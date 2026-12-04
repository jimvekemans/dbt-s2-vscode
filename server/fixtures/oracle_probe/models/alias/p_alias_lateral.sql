select qty * 2 as dbl, dbl + 1 as dbl_next, id * 100 as id, id + 1 as from_column
from {{ ref('base_left') }}
