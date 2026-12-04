{{ config(materialized='view') }}
with base_left as (select qty, id from {{ ref('base_left') }})
select * from base_left
