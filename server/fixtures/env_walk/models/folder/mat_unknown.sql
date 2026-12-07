{{ config(materialized=env_var('S2W_MAT_UNKNOWN')) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
