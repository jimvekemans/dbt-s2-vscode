select * from {{ source('raw', 'orders_stream') }}
