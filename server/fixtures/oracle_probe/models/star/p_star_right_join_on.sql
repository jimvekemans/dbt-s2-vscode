{{ config(materialized='view') }}
select *
from {{ ref('base_left') }} as l
right join {{ ref('base_third') }} as t on l.id = t.left_ref
