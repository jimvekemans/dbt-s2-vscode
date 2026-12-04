with prices as (
    select with (materialize = off) * from raw.price_changes
),
products as (
    select with (materialize = off) * from raw.products
)
select
    p.product_id,
    p.product_name,
    c.price,
    c.changed_at as valid_from,
    coalesce(
        lead(c.changed_at) over (partition by c.product_id order by c.changed_at),
        '9999-12-31' :> datetime(6)
    ) as valid_to
from products p
join prices c on c.product_id = p.product_id
option (materialize_ctes = "OFF")
