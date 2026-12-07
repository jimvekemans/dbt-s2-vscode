{% if not execute %}{{ config(materialized='table', shard_key=[env_var('S2W_PARSE_DIRECT')]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
