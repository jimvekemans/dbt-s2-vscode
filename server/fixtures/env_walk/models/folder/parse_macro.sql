{% if not execute %}{{ cfg_parse_outer() }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
