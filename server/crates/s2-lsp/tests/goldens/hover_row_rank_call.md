**rn** · window · bigint

```sql
row_number() over (partition by s.hub_customer_hkey order by s.dv_cdc_ts desc)
```

Comes from
- [raw.sat_customer_details.hub_customer_hkey](file://{root}/models/sources.yml#L16)
- [raw.sat_customer_details.dv_cdc_ts](file://{root}/models/sources.yml#L20)

Feeds no columns downstream · used to filter or join in 1 model
