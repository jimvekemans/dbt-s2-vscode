{% set d = {'shard_key': [env_var('S2W_CFG_DICT')]} %}
{{ config(materialized='table', **d) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
