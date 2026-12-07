{{ config(pre_hook="insert into audit values ('{{ env_var('S2W_CFG_HOOK') }}')", post_hook=["select '{{ env_var('S2W_CFG_POSTHOOK') }}'"]) }}
select hub_customer_hkey, customer_bk from {{ source('raw', 'hub_customer') }}
