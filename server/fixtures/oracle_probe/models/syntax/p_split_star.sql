{{ config(materialized='view') }}
select *
from {{ ref('base_third') }} as t
join table(split(t.Third_Note, 'n') :> array(text))
