select third_key, Third_Note, left_ref
from {{ source('probe', 'probe_third') }}
