select
    id,
    row_number() over (partition by code order by id),
    sum(qty) over (partition by code),
    lag(qty, 1) over (order by id)
from {{ ref('base_left') }}
