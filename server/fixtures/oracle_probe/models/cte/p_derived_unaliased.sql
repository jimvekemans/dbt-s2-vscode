select *
from (
    select count(*), code, case when code = ',' then 1 end
    from {{ ref('base_left') }}
    group by code
) as d
