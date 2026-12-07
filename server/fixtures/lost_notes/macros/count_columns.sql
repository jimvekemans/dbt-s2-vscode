{#- How many columns `relation` has. Asks the warehouse. -#}
{% macro count_columns(relation) %}
  {{ return(adapter.get_columns_in_relation(relation) | length) }}
{% endmacro %}
