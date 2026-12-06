select
    customers.hub_customer_hkey,
    customers.customer_bk,
    details.customer_name,
    details.country_code
from {{ ref('hub_customer') }} as customers
join {{ ref('sat_customer') }} as details on details.hub_customer_hkey = customers.hub_customer_hkey
