{% macro generate_hub(source_table) -%}
{%- set src = source('raw', source_table) -%}
{%- if execute -%}
{%- set rel = api.Relation.create(database="raw_vault", identifier=source_table) -%}
{%- set ns = namespace(bk=none) -%}
{%- for col in adapter.get_columns_in_relation(rel) -%}
{%- if col.name.endswith('_bk') -%}{%- set ns.bk = col.name -%}{%- endif -%}
{%- endfor -%}
select
    *,
    substring_index({{ ns.bk }}, '|', 1) as {{ ns.bk }}_system,
    substring_index({{ ns.bk }}, '|', -1) as {{ ns.bk }}_key
from {{ src }}
{%- else -%}
select * from {{ src }}
{%- endif -%}
{%- endmacro %}
