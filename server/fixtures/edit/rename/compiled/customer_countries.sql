select customer_name, country_name
from `analytics`.`sat_customer` as details
join `analytics`.`ref_country` as countries using (country_code)
