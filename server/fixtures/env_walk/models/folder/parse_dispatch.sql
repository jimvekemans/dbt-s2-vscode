{% if not execute %}{{ cfg_dispatched() }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
