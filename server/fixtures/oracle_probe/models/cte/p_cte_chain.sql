with renamed as (
    select id as left_key, qty from {{ ref('base_left') }}
),
doubled as (
    select *, qty * 2 as dbl from renamed
)
select * from doubled
