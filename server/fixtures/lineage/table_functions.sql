select
    e.event_id,
    j.table_col :> json as item,
    s.table_col as tag
from raw.events e
join table(json_to_array(e.payload::items)) j
join table(split(e.tag_list, ',') :> array(text)) s
