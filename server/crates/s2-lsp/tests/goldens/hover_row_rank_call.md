**row_rank**(partition_by, order_by) · macro · [macros/row_rank.sql](file://{root}/macros/row_rank.sql#L1)

Renders to

```sql
row_number() over (partition by s.hub_customer_hkey order by s.dv_cdc_ts desc)
```
