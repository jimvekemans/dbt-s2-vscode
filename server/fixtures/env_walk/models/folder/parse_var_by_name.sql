{% set n = 'walk_' ~ 'var' %}{% if not execute %}{% set t = var(n) %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
