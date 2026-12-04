select id, left_id, code, label, qty
from {{ source('probe', 'probe_right') }}
