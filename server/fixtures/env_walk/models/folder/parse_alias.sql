{% set f = cfg_alias_target %}{% if not execute %}{{ config(materialized='table', shard_key=[f()]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
