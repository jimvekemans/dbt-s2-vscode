{#- Every hub holds one row that stands for "no customer"; reports leave it out. -#}
{% macro without_ghost_customer() -%}
where hub_customer_hkey <> '00000000000000000000000000000000'
{%- endmacro %}
