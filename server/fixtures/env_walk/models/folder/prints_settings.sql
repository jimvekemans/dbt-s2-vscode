{{ config(docs={'node_color': env_var('S2W_PRINT_COLOR')}, tags=[env_var('S2W_PRINT_TAG')]) }}
select
    '{{ model.config.docs.node_color }}' as printed_color,
    '{{ config.get("docs")["node_color"] }}' as printed_again,
    '{{ model.tags | join(",") }}' as printed_tags
