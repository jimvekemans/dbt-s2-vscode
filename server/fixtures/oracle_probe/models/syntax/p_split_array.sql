select l.id, s.*
from {{ ref('base_left') }} as l
join table(split(l.csv_list, ',') :> array(text)) as s
