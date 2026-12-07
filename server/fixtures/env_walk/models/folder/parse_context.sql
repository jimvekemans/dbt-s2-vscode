{% set n = 'cfg_alias_' ~ 'target' %}{% if not execute %}{{ config(materialized='table', shard_key=[context[n]()]) }}{% endif %}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
