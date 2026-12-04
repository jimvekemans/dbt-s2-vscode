select
    rider_id,
    ride_id,
    row_number() over w as ride_seq,
    sum(distance_km) over w as running_km
from raw.rides
window w as (partition by rider_id order by started_at)
