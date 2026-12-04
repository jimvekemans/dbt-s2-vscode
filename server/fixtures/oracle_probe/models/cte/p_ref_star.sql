{{ config(materialized='view') }}
select * from {{ ref('p_unaliased_aggregate') }}
