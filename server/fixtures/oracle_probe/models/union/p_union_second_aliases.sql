{{ config(materialized='view') }}
select id, code from {{ ref('base_left') }}
union
select id as other_id, label as other_label from {{ ref('base_right') }}
