select hub_customer_hkey, customer_bk, dv_load_ts
from `raw_vault`.`hub_customer`

where hub_customer_hkey not in (select hub_customer_hkey from `analytics`.`hub_customer`)
