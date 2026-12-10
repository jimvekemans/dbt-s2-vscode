select
    o.order_id,
    length(o.status) as status_length,
    o.status || '_checked' as status_tag,
    ifnull(o.amount, 0) as amount,
    str_to_date(o.ordered_at, '%Y-%m-%d') as ordered_on
from {{ ref('stg_orders') }} as o, {{ ref('stg_customers') }} as c
where o.customer_id = c.customer_id
union
select
    r.order_id,
    char_length(r.status) as status_length,
    r.status as status_tag,
    r.amount,
    r.ordered_at as ordered_on
from {{ ref('stg_orders') }} as r
inner join {{ ref('stg_customers') }} as d using (customer_id)
where d.country_code = 'BE'
