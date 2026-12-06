select customer_name, country_name
from {{ ref('sat_customer') }} as details
join {{ ref('ref_country') }} as countries using (country_code)
