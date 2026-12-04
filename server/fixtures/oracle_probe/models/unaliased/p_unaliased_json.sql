select id, doc::k, doc::$s, doc::k::n, doc::arr, json_length(doc::arr)
from {{ ref('base_left') }}
