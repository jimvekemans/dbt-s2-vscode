{% macro import_inputs(inputs) -%}
with {% for input in inputs -%}
{%- set entry = {"input": input} if input is string else input -%}
{%- set relation = source(entry["source"], entry["input"]) if entry.get("source") else ref(entry["input"]) -%}
{{ ", " if not loop.first }}{{ entry.get("alias") or entry["input"] }} as (select * from {{ relation }})
{%- endfor %}
{%- endmacro %}
