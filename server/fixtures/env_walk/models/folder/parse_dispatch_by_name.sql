{% set n = 'cfg_' ~ 'dispatched' %}{% if not execute %}{{ adapter.dispatch(n)() }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
