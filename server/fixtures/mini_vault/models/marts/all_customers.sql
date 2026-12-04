select hub_customer_hkey, customer_bk, 'vault' as origin from {{ ref('hub_customer') }}
union all
select hub_customer_hkey, customer_bk, 'legacy' as origin from {{ ref('stg_customer_legacy') }}
