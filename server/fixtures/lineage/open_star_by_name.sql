with staged as (
    select *, now() as staged_at from raw.feed
)
select s.*, s.feed_id as feed_key, batch_no
from staged s
