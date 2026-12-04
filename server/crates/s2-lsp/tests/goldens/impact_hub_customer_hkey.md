### Impact of changing `hub_customer.hub_customer_hkey`

**3 columns in 3 models** take their value from it; **2 models** filter or join on it.

| Layer | Columns | Models | Models filtering or joining |
|---|---:|---:|---:|
| analytics | 3 | 3 | 2 |

#### Value flows into

| Layer | Column | How | Hops | Where |
|---|---|---|---:|---|
| analytics | all_customers.hub_customer_hkey | copied | 1 | [models/marts/all_customers.sql:1](models/marts/all_customers.sql#L1) |
| analytics | dim_customer.hub_customer_hkey | copied | 1 | [models/marts/dim_customer.sql:1](models/marts/dim_customer.sql#L1) |
| analytics | customer_profile.profile_hub_customer_hkey | renamed | 2 | [models/marts/customer_profile.sql:3](models/marts/customer_profile.sql#L3) |

#### Used to filter or join

| Layer | Model | On | As | Where |
|---|---|---|---|---|
| analytics | dim_customer | hub_customer.hub_customer_hkey | join key | [models/marts/dim_customer.sql:3](models/marts/dim_customer.sql#L3) |
| analytics | sat_customer_details | hub_customer.hub_customer_hkey | join key | [models/raw_vault/sat_customer_details.sql:9](models/raw_vault/sat_customer_details.sql#L9) |
