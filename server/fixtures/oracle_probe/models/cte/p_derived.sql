select d.*, d.dbl + 1 as next_dbl
from (select id, qty * 2 as dbl from {{ ref('base_left') }}) as d
