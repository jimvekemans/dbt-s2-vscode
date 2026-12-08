select
    hub_customer_hkey,
    {% call wrapper_call() %}'{{ env_var("S2W_SQL_CALL") }}'{% endcall %} as blocked,
    '{% filter upper %}{{ env_var("S2W_SQL_FILTER") }}{% endfilter %}' as shouted,
    {{ plain_col('hub_customer_hkey') }} as plain
from {{ source('raw', 'hub_customer') }}
