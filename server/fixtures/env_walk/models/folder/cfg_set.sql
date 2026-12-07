{% set t = env_var('S2W_CFG_SET') %}
{{ config(materialized='table', tags=[t], shard_key=[t], primary_key=[t], unique_key=t) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
