{{ config(materialized='view') }}
select * from {{ ref('base_left') }} natural join {{ ref('base_right') }}
