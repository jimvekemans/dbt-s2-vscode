select customer_id, email
from (
    select
        customer_id,
        email,
        row_number() over (partition by customer_id order by updated_at desc) as rn
    from raw.customer_versions
) ranked
where rn = 1
