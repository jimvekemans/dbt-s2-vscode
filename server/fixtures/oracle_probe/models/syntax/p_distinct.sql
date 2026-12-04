select distinct code, qty > 2 from {{ ref('base_left') }}
