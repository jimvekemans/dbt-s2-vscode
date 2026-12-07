{{ config(materialized='table', shard_key=['hub_customer_hkey'], indexes=[{'columns': [env_var('S2W_CFG_INDEXES')], 'unique': True}]) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
