{{ config(materialized='view') }}
select distinct distinct code from {{ ref('base_left') }}
