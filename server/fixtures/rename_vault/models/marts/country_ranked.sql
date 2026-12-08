with final as (
    select country_code, country_name as label
    from {{ ref('ref_country') }}
)
select * from final
order by label
