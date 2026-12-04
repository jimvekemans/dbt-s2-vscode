{% macro import_dependencies(deps) -%}
with
{%- for dep in deps %}
{%- set parts = dep.split('.') %}
{%- if parts | length == 2 %}
{{ parts[1] }} as (select with (materialize = off) * from {{ source(parts[0], parts[1]) }})
{%- else %}
{{ dep }} as (select with (materialize = off) * from {{ ref(dep) }})
{%- endif %}{{ "," if not loop.last }}
{%- endfor %}
{%- endmacro %}
