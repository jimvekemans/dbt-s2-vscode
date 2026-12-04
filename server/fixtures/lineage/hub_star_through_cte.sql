with source as (
    select * from raw.bikes
),
hashed as (
    select
        *,
        md5(upper(trim(serial_no))) :> binary(16) as bike_hk,
        loaded_at :> datetime(6) as load_ts,
        'raw.bikes' as record_source
    from source
)
select bike_hk, serial_no, model_name, load_ts, record_source
from hashed
