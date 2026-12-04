{{ config(materialized='view') }}
select
    id,
    (select max(qty) from {{ ref('base_right') }}),
    id in (1, 2),
    exists (select 1 from {{ ref('base_third') }} as t where t.left_ref = l.id)
from {{ ref('base_left') }} as l
