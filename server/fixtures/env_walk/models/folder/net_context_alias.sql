{% set c = context %}{% if not execute %}{% set t = c['cfg_alias_target']() %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
