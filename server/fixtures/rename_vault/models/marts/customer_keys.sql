select hub_customer_hkey, customer_bk from {{ ref('customers_current') }}
