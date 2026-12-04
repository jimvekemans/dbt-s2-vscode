{{ config(materialized='view') }}
select *
from {{ ref('base_left') }}
natural join (select qty, label, code, id from {{ ref('base_right') }}) as r
