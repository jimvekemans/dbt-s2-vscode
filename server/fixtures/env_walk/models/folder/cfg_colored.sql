select
    hub_customer_hkey,
    customer_bk,
    '{{ model.config.docs.node_color }}' as printed_color,
    '{{ config.get("docs")["node_color"] }}' as printed_again,
    '{{ print_node_color() }}' as printed_by_macro
from {{ source('raw', 'hub_customer') }}
