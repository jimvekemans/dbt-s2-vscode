{{ config(materialized='view') }}
select * from {{ ref('base_left') }} join {{ ref('base_right') }} using (ID, Code, QTY)
