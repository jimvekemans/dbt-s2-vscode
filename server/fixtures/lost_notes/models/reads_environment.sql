{%- set asked = api.Relation.create(schema=target.schema, identifier='undeclared_reading') -%}
select {{ count_columns(asked) }} as n, '{{ env_var("LOST_TAG", "none") }}' as tag
