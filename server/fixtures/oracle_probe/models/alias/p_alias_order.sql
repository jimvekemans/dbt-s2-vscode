{{ config(materialized='view') }}
select id, -qty as qty
from {{ ref('base_left') }}
order by qty
