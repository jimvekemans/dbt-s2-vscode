{{ config(materialized='view') }}
with c as (
    select qty+1, upper( code ), `qty` + 6 from {{ ref('base_left') }}
)
select * from c
