with final as (
    select * from {{ ref('ref_country') }}
)
select * from final
