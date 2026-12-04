### Impact of changing `hub_customer.hub_customer_hkey`

**3 columns in 3 models** take their value from it, and **2 models** filter or join on it.

#### Columns that take their value from it

| Layer | Column | How | Steps away | Where |
|---|---|---|---:|---|
| analytics | all_customers.hub_customer_hkey | copied | 1 | [models/marts/all_customers.sql:1](models/marts/all_customers.sql#L1) |
| analytics | dim_customer.hub_customer_hkey | copied | 1 | [models/marts/dim_customer.sql:1](models/marts/dim_customer.sql#L1) |
| analytics | customer_profile.profile_hub_customer_hkey | renamed | 2 | [models/marts/customer_profile.sql:3](models/marts/customer_profile.sql#L3) |

#### Models that filter or join on it

| Layer | Model | Column used | Used for | Where |
|---|---|---|---|---|
| analytics | dim_customer | hub_customer.hub_customer_hkey | joining | [models/marts/dim_customer.sql:3](models/marts/dim_customer.sql#L3) |
| analytics | sat_customer_details | hub_customer.hub_customer_hkey | joining | [models/raw_vault/sat_customer_details.sql:9](models/raw_vault/sat_customer_details.sql#L9) |
