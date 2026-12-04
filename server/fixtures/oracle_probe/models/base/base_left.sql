-- Explicit columns: unlike the YAML of a source, they give a trusted column order.
select id, code, qty, Price, Mixed_Name, doc, csv_list
from {{ source('probe', 'probe_left') }}
