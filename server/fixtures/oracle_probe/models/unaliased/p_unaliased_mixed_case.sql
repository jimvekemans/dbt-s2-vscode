select ID, Code, `QTY`, price, mixed_name from {{ ref('base_left') }}
