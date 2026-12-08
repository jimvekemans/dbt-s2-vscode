{# Reads the environment. #}
{% macro tag_from_env() %}{{ env_var('S2W_MACRO_TAG') }}{% endmacro %}

{% macro cfg_macro() %}{{ config(materialized='table', shard_key=[env_var('S2W_CFG_IN_MACRO')]) }}{% endmacro %}

{% macro wrapper_call() %}wrap({{ caller() }}){% endmacro %}

{% macro plain_col(name) %}coalesce({{ name }}, 0){% endmacro %}

{% macro get_env(name) %}{{ env_var(name) }}{% endmacro %}

{% macro cfg_parse() %}{{ config(materialized='table', shard_key=[env_var('S2W_PARSE_MACRO')]) }}{% endmacro %}

{% macro cfg_parse_outer() %}{{ cfg_parse() }}{% endmacro %}

{% macro cfg_dispatched() %}{{ adapter.dispatch('cfg_dispatched')() }}{% endmacro %}

{% macro default__cfg_dispatched() %}{{ config(materialized='table', shard_key=[env_var('S2W_PARSE_DISPATCH')]) }}{% endmacro %}

{% macro cfg_alias_target() %}{{ env_var('S2W_PARSE_ALIAS') }}{% endmacro %}

{% macro cfg_var_value() %}{{ var('walk_var') }}{% endmacro %}

{% macro print_node_color() %}{{ model.config.docs.node_color }}{% endmacro %}

{% test env_check(model, column_name) %}select {{ column_name }} from {{ model }} where {{ column_name }} = '{{ env_var("S2W_TEST_GENERIC") }}'{% endtest %}
