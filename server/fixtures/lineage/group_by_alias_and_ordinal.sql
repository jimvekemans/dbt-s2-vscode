select
    date(sold_at) as sale_day,
    store_id,
    count(*) as sales,
    sum(amount) as revenue
from raw.sales
group by sale_day, 2
having sum(amount) > 0
