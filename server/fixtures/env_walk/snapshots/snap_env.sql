{% snapshot snap_env %}
{{ config(target_schema='snaps', unique_key='hub_customer_hkey', strategy='check', check_cols='all', tags=[env_var('S2W_SNAP_CFG')]) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
{% endsnapshot %}
