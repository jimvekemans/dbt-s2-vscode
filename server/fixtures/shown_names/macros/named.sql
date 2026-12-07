{#- Names the variables the project reads, so that dbt S2 knows their values. -#}
{% macro named() %}
  {{- env_var('SHOWN_RELATION', '') }}{{ env_var('SHOWN_ALIAS', '') }}{{ env_var('SHOWN_SECRET', '') -}}
{% endmacro %}
