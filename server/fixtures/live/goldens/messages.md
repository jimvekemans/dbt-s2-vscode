# Live mode: the texts a user reads

Golden texts for M6. Tests compare against these blocks verbatim (the text inside each fence).
Names come from the `live_shop` fixture. Words that never appear in any of them: ADBC, Arrow,
sidecar, snapshot.

Numbers use a comma for thousands. Times: `0.4 s` below ten seconds, `12 s` from ten, `1 min 05 s`
from sixty. Segments of a result header are joined by ` · `.

## consent-prompt

Modal. Button: `Go live`. Asked once per host, port and user.

```
Go live on 127.0.0.1:3306 as dbt_s2_dev?

Target default of profile live_shop, database dbt_s2_fixture.

dbt S2 only sends read-only statements: the SELECT you preview, check, explain or profile, and column lists from information_schema. It runs your SELECT as written, including any functions it calls. Everything it sends is kept in the statement log.

The password comes from your dbt profile. dbt S2 does not store or show it.
```

## missing-variable

```
Cannot go live: the dbt profile needs SINGLESTORE_PASS, which is not set. dbt S2 reads variables from your shell, .env, .devcontainer/.env and the file in dbtS2.envFile.
```

## missing-variables

```
Cannot go live: the dbt profile needs SINGLESTORE_HOST and SINGLESTORE_PASS, which are not set. dbt S2 reads variables from your shell, .env, .devcontainer/.env and the file in dbtS2.envFile.
```

## not-singlestore

```
Cannot go live: target default of profile live_shop is of type postgres. dbt S2 connects to SingleStore only.
```

## cannot-connect

```
Cannot reach 127.0.0.1:3399 (connection refused). dbt S2 stays offline.
```

## access-denied

```
SingleStore refused the login for dbt_s2_dev on 127.0.0.1:3306 (1045). Check the user and password in your dbt profile. dbt S2 stays offline.
```

## string-rules

```
Cannot go live: this session uses sql_mode ANSI_QUOTES, which changes where text values end. dbt S2 cannot promise read-only statements under it.
```

## driver-not-found

```
Cannot go live: the SingleStore driver was not found. Tried:
  /home/dev/.vscode-server/extensions/dbt-s2/server/lib/dbt/libadbc_driver_singlestore.so
  /usr/local/lib/dbt/libadbc_driver_singlestore.so
Set dbtS2.live.driverPath to the file, then restart the dbt S2 server.
```

## result-header-model

```
order_payments · default · 37 rows · 0.4 s
```

## result-header-cte-capped

```
paid · order_payments · default · 200 rows, more exist · 1.8 s
```

## result-header-substituted

```
daily_revenue · default · 200 rows, more exist · 2.3 s · 2 tables from the shared build (run), 1 computed on the fly
```

## result-header-incremental

```
orders_incremental · default · incremental run · 12 rows · 0.3 s · last saved version
```

## result-header-empty

```
stg_payments · default · 0 rows · 0.2 s
```

## result-header-cancelled

```
order_payments · default · cancelled after 4.2 s
```

## result-header-time-limit

```
customer_orders · default · stopped after 60 s (time limit)
```

## result-header-size-limit

```
stg_customers · default · 1,204 rows, stopped at 16 MB · 3.1 s
```

## refused-statement

Shown in the Results panel in place of rows, with the reason from the guard.

```
Not sent: this is 2 statements. dbt S2 sends one SELECT at a time.
```

## diagnostic-unknown-column

On the column reference in the template. Source `dbt S2 (warehouse)`, severity error.

```
Unknown column 'o.statuss' in 'field list' (SingleStore 1054)
```

## diagnostic-missing-table

On the `source(...)` or `ref(...)` call.

```
Table 'dbt_s2_fixture.raw_regions' doesn't exist (SingleStore 1146)
```

## diagnostic-syntax

On the template line of the text after `near`. The engine's own line number counts lines of the
statement that was sent, so it is left out, and so is "check the manual that corresponds to your
MySQL server version".

```
Syntax error near 'form stg_orders o' (SingleStore 1064)
```

## diagnostic-lineage-differs

On the model's first line. Severity warning.

```
Lineage differs from the warehouse: dbt S2 traced 5 columns, SingleStore returns 6. Not traced: note.
```

## upstream-cap

On the first `ref(...)` whose model is missing.

```
Cannot preview daily_revenue: 23 upstream models are not built, and dbt S2 computes at most 20 on the fly. Build them first:
dbt run --select stg_customers stg_orders stg_payments
```

The command lists every missing model in dependency order (three shown here).

## profile-prompt

Modal. Button: `Run and profile`.

```
Profile customer_orders?

This runs the whole query: about 400,000 rows are read and then discarded. It stops after 120 s.
```
