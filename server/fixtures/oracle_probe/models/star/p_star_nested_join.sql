{{ config(materialized='view') }}
select *
from {{ ref('base_third') }} as t
join ({{ ref('base_left') }} as l join (select left_id, label from {{ ref('base_right') }}) as r on l.id = r.left_id)
    on t.left_ref = l.id
