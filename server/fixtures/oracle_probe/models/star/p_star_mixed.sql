{{ config(materialized='view') }}
select l.code, t.*, l.id from {{ ref('base_left') }} as l left join {{ ref('base_third') }} as t on l.id = t.left_ref
