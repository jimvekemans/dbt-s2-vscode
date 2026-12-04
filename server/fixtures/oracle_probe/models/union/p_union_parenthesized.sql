{{ config(materialized='view') }}
(select qty as amount, code from {{ ref('base_left') }})
union all
(select qty, label from {{ ref('base_right') }})
