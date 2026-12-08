{%- set asked = api.Relation.create(schema=target.schema, identifier='undeclared_plain') -%}
select {{ count_columns(asked) }} as n
