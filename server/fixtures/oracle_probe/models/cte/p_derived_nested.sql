{{ config(materialized='view') }}
select * from (select * from (select code, id from {{ ref('base_left') }}) as inner_d) as outer_d
