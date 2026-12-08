{% set top = env_var('S2W_SQL_TOP') %}
with a as (
    select
        '{{ env_var("S2W_SQL_STRING") }}' as s,
        cast(customer_bk as varchar({{ env_var("S2W_SQL_CAST") }})) as c, -- {{ env_var("S2W_SQL_COMMENT") }}
        hub_customer_hkey
    from {{ source('raw', 'hub_customer') }}
),
b as (select * from a),
c as (select * from b),
d as (select '{{ top }}' as late, s, c, hub_customer_hkey from c)
select * from d limit {{ env_var("S2W_SQL_LIMIT") }}
