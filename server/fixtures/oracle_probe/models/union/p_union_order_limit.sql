{{ config(materialized='view') }}
select id as k, code from {{ ref('base_left') }}
union all
select id, label from {{ ref('base_right') }}
order by id
limit 2
