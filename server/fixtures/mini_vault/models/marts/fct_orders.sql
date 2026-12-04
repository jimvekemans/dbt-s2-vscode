{{ config(materialized='incremental', unique_key='order_id') }}
select order_id, hub_customer_hkey, order_ts, amount
from {{ source('raw', 'orders_stream') }}
{% if is_incremental() %}
where order_ts > (select max(order_ts) from {{ this }})
{% else %}
where order_ts >= '2020-01-01'
{% endif %}
