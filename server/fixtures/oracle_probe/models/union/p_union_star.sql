{{ config(materialized='view') }}
select * from {{ ref('base_third') }}
union all
select id, code, qty from {{ ref('base_left') }}
