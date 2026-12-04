select upper(code) as code_upper, count(*) as n
from {{ ref('base_left') }}
group by code_upper
