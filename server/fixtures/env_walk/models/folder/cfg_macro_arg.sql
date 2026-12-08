{{ config(materialized='table', tags=[tag_from_env()], shard_key=[tag_from_env()]) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
