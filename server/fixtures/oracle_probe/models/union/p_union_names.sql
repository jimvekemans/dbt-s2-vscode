select id, code as first_name from {{ ref('base_left') }}
union all
select left_id, label from {{ ref('base_right') }}
