{{ config(materialized='view') }}
select with (materialize = off) * from {{ ref('base_left') }}
