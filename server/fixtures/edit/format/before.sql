{{ config(materialized='table',
   shard_key=['hub_customer_hkey'], full_refresh_strategy='swap', chunks=4, chunk_output_by='hub_customer_hkey') }}
-- Orders per customer, one row per customer. The amounts are in the currency of the order and are never converted here.
WITH customers AS (
  SELECT * FROM {{ ref('hub_customer') }}
  {{ chunk_where('hub_customer_hkey') }}
),
orders as (select hub_order_hkey,amount,order_ts from {{ref('sat_order')}} where order_ts>='2020-01-01'),
links AS (SELECT * FROM {{ ref('link_customer_order') }})
SELECT customers.hub_customer_hkey,
       COUNT(*) AS order_count, /* how many */
       SUM(orders.amount) AS total_amount,
       MAX(CASE WHEN orders.amount>0 THEN orders.order_ts END) AS last_paid_ts
FROM customers
JOIN links ON links.hub_customer_hkey=customers.hub_customer_hkey
LEFT JOIN orders ON orders.hub_order_hkey=links.hub_order_hkey
{% if is_incremental() %}
WHERE orders.order_ts > (SELECT MAX(last_paid_ts) FROM {{ this }})
{% endif %}
GROUP BY customers.hub_customer_hkey
