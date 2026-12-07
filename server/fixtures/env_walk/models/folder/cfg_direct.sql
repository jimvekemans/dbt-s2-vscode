{{ config(tags=[env_var('S2W_CFG_DIRECT_TAG')], shard_key=[env_var('S2W_CFG_DIRECT_KEY')]) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
