with web as (
    select order_ref, ordered_at, 'web' as channel from raw.web_orders
),
shop as (
    select receipt_no as order_ref, sold_at as ordered_at, 'shop' as channel
    from raw.shop_sales
)
select order_ref, ordered_at, channel from web
union all
select order_ref, ordered_at, channel from shop
