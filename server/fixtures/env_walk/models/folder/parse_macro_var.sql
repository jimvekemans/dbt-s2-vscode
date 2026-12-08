{% if not execute %}{{ config(materialized='table', shard_key=[cfg_var_value()]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
