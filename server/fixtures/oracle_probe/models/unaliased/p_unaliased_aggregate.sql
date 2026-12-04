select code, count(*), sum(qty), max(Price), count(distinct id), avg(qty) > 2
from {{ ref('base_left') }}
group by code
