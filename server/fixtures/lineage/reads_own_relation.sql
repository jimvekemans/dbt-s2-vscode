select l.reading_id, l.meter_id, l.read_at
from raw.meter_readings l
where l.read_at > (
    select coalesce(max(h.read_at), '1900-01-01') from dw.meter_history h
)
