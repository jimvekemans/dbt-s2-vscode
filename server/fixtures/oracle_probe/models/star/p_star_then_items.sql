{{ config(materialized='view') }}
select *, qty * 2 as twice from {{ ref('base_third') }} as t join {{ ref('base_left') }} as l on l.id = t.left_ref
