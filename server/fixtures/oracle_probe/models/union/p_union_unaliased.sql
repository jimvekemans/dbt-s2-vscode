{{ config(materialized='view') }}
select qty+1, Code from {{ ref('base_left') }}
union all
select qty, label from {{ ref('base_right') }}
