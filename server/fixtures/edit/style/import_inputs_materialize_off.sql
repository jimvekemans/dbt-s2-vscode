{% macro import_inputs(inputs, hint=none) %}
    with
        {% for input in inputs -%}
            {{ import_one(input, hint) }} {%- if not loop.last -%}, {% endif %}
        {%- endfor -%}
{% endmacro %}

{% macro import_one(input, hint=none) %}
    {%- set is_entry = input is mapping -%}
    {%- set name = input.input if is_entry else input -%}
    {%- set source_name = input.source if is_entry and input.source else none -%}
    {%- set alias = input.alias if is_entry and input.alias else name -%}
    {%- set inline = input.get("inline", true) if is_entry else true -%}
    {%- set option = "with (materialize = off) " if inline else "" -%}
    {{ alias }} as (
        select {{ option }}*
        from
            {% if source_name -%}
                {{ source(source_name, name) }}
            {%- else -%}
                {{ ref(name) }}
            {%- endif %}
    )
{% endmacro %}
