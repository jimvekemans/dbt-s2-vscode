{#- How many columns of `relation` `other` has too, by name. Asks the warehouse for both. -#}
{% macro count_shared_columns(relation, other) %}
  {%- set theirs = [] -%}
  {%- for column in adapter.get_columns_in_relation(other) -%}
    {%- do theirs.append(column.name | lower) -%}
  {%- endfor -%}
  {%- set shared = [] -%}
  {%- for column in adapter.get_columns_in_relation(relation) -%}
    {%- if column.name | lower in theirs -%}
      {%- do shared.append(column.name) -%}
    {%- endif -%}
  {%- endfor -%}
  {{ return(shared | length) }}
{% endmacro %}
