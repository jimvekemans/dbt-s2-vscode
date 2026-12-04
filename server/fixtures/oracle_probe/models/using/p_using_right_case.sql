{{ config(materialized='view') }}
select *
from (select id as Shared_Key, code from {{ ref('base_left') }}) as l
right join (select left_id, id as shared_key, label from {{ ref('base_right') }}) as r
    using (SHARED_KEY)
