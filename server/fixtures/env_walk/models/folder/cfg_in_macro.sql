{{ cfg_macro() }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
