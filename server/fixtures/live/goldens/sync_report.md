# Warehouse columns for live_shop

Read from 127.0.0.1:3306 as dbt_s2_dev (target default) on 2026-12-07 09:12.

| | |
|---|---|
| Tables asked for | 5 |
| Found | 4 |
| Not found | 1 |
| Columns traced with certainty, from YAML alone | 79.4% |
| With the warehouse's columns | 100.0% |

## Not found

Declared in YAML or asked for by a macro, but dbt_s2_dev cannot see them in the warehouse: the table does not exist, or the user may not read it.

| Table | In the warehouse | Asked for by |
|---|---|---|
| shop.raw_regions | dbt_s2_fixture.raw_regions | sources.yml |

## Declared in YAML, absent in the warehouse

| Source | Column |
|---|---|
| shop.raw_customers | email |

## In the warehouse, missing from YAML

Columns that models read come first.

| Table | Column | Type | Read by |
|---|---|---|---|
| shop.raw_orders | status | varchar(20) | stg_orders |
| shop.raw_orders | ordered_at | datetime(6) | stg_orders |
| shop.raw_payments | payment_id | bigint(20) | stg_payments |
| shop.raw_payments | order_id | bigint(20) | stg_payments |
| shop.raw_payments | paid_amount | decimal(18,2) | stg_payments |
| shop.raw_payments | method | varchar(20) | stg_payments |
| shop.raw_payments | paid_at | datetime(6) | stg_payments |
| shop.raw_orders | note | text | |

## Not a source

A macro asked for these tables at compile time. They are not declared in YAML.

| Table | Columns | Asked for by |
|---|---|---|
| dbt_s2_fixture.raw_payments_archive | 6 | payment_columns |

## YAML to copy

```yaml
sources:
  - name: shop
    tables:
      - name: raw_orders
        columns:
          - name: status
            data_type: varchar(20)
          - name: ordered_at
            data_type: datetime(6)
          - name: note
            data_type: text
      - name: raw_payments
        columns:
          - name: payment_id
            data_type: bigint(20)
          - name: order_id
            data_type: bigint(20)
          - name: paid_amount
            data_type: decimal(18,2)
          - name: method
            data_type: varchar(20)
          - name: paid_at
            data_type: datetime(6)
```
