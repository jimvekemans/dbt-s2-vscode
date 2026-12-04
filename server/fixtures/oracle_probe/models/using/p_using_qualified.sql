{{ config(materialized='view') }}
select base_right.*, base_left.Price from {{ ref('base_left') }} join {{ ref('base_right') }} using (id, code, qty)
