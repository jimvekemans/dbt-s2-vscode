{{ config(materialized='view') }}
select l.id, t.*
from {{ ref('base_left') }} as l
join table(json_to_array(l.doc::arr)) as t
