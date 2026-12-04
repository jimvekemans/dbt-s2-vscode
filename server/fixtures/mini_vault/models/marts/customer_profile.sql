{%- set dim = ref('dim_customer') -%}
select
{%- for column in adapter.get_columns_in_relation(dim) %}
    {{ column.name }} as profile_{{ column.name }},
{%- endfor %}
    current_date() as profiled_on
from {{ dim }}
