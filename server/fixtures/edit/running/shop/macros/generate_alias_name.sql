{# The adapter leaves the schema out of a relation's name: every probe model gets this prefix instead. #}
{% macro generate_alias_name(custom_alias_name=none, node=none) -%}
    l4probe__{{ custom_alias_name or node.name }}
{%- endmacro %}
