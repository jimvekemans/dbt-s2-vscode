select code as qty, count(*) as n
from {{ ref('base_left') }}
group by qty
