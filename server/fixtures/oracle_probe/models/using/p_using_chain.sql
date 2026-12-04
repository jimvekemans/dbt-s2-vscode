{{ config(materialized='view') }}
select *
from (select id as a, qty as b, code as c from {{ ref('base_left') }}) as x
join (select code as c, label as d from {{ ref('base_right') }}) as y using (c)
join (select label as d, id as a, qty as e from {{ ref('base_right') }}) as z using (d, a)
