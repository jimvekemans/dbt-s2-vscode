{% if not execute %}{% set t = walk_pkg['walk_same']() %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
