select id, qty * 10 as qty
from {{ ref('base_left') }}
having qty > 30
