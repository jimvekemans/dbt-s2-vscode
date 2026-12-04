{{ config(materialized='view') }}
select l.*, l.code as code_again from {{ ref('base_left') }} as l
