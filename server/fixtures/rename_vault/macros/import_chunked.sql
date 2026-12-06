{#- An import CTE with a chunk filter, the way a project wraps the chunk macros. -#}
{% macro import_chunked(model_name, chunk_key) -%}
{{ model_name }} as (
    select * from {{ ref(model_name) }}
    {{ chunk_where(chunk_key) }}
)
{%- endmacro %}
