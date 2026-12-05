# live-spike findings (M6.0)

Throwaway spike for M6 (live mode). Engine: SingleStore 10.10.0, Developer Image Edition, local
container, 1 aggregator + 1 leaf. Everything below was measured, not read from documentation, unless a
line says "inferred".

## Setup (done by hand through the container's own SQL client, as root)

| Object | What |
|---|---|
| `dbt_s2_fixture` | `sql/fixture.sql`: `type_probe` (43 columns, 3 rows: rich / all NULL / zero and empty), `type_probe_geography` (rowstore), `customers` (50,000 rows, shard key `customer_id`), `orders` (400,000 rows, shard key `order_id`), `digits` |
| `dbt_s2_scale` | `sql/make_scale.sh 1 1000`: 1,000 empty columnstore tables, 20 columns each |
| user `dbt_s2_ro` | `GRANT SELECT` on both databases, nothing else. Password in `~/.cache/dbt-s2/live/ro_user.env` (mode 600), never printed |

All three are dropped when M6 verification ends.

## Gate 4 (part): comments and `sql_mode`, through the container's client

| Statement | Result |
|---|---|
| `select 1 /*! + 1 */` | `1`. The engine treats `/*! … */` as a plain comment. sqlparser's `SingleStoreDialect` expands it (it delegates to MySQL), so parser and engine disagree on such text. Refusing the marker stays right |
| `select 1 /*!99999 + 1 */` | `1` |
| `set session sql_mode = 'ANSI_QUOTES'` | accepted; `@@sql_mode` = `ANSI_QUOTES,STRICT_ALL_TABLES`; `select "abc"` then fails with 1054 (identifier) |
| `set session sql_mode = 'NO_BACKSLASH_ESCAPES'` | accepted without error and ignored: `@@sql_mode` stays `STRICT_ALL_TABLES`, `length('a\\b')` = 3 |
| `set session sql_mode = 'PIPES_AS_CONCAT'` | accepted; `'a' \|\| 'b'` = `ab` |
| `set session sql_mode = 'ANSI'` | `PIPES_AS_CONCAT,ANSI_QUOTES,ONLY_FULL_GROUP_BY,STRICT_ALL_TABLES` |
| default | `STRICT_ALL_TABLES,NO_AUTO_CREATE_USER`, time zone `UTC` |

Consequence: the live session must be refused when `@@sql_mode` contains `ANSI_QUOTES`. The check for
`NO_BACKSLASH_ESCAPES` stays as a guard against a future engine that honours it.

## Gate 5: statement shapes (`sql/engine_facts.sql`, as `dbt_s2_ro`)

| Shape | Accepted |
|---|---|
| `select * from (with a as (…) select * from a) as s2_preview limit 5` | yes |
| `with outer_cte as (with inner_cte as (…) select … from inner_cte) select … from outer_cte` | yes |
| both, with `select with (materialize = off) …` inside | yes |
| `with recursive r as (select <from a table> union all select n + 1 from r where …)`, plain, wrapped, nested in a CTE, followed by another CTE | yes |
| `with recursive r as (select 1 as n union all …)` (base case without a table) | **no**: error 2730 "recursive CTE select cannot be materialized", for root too |
| `select * from (select … order by x desc) as s limit 3` | runs, but the order is **not** kept (returned 19112, 14712, 16712 instead of the three largest) |
| `select * from (select 1 as a, 2 as a) as s` | **no**: 1060 duplicate column name |
| `with c as (select 1 as a, 2 as a) select 1 from c` | **no**: 1060, even when the columns are unused |
| `select 1 as a, 2 as a` (top level) | yes |

Consequences: the derived-table wrap is safe for anything dbt can build as a table, view or CTE
(duplicate names are already illegal there). A query that ends in `ORDER BY` must get the limit
appended, never wrapped.

## Gate 10: memory for the shadow

| Point | Container memory | `Total_server_memory` | `Alloc_table_memory` |
|---|---|---|---|
| before `dbt_s2_scale` | 1.119 GiB | 309.8 MB | 182.8 MB |
| 200 empty tables | 1.202 GiB | 326.5 MB | 190.1 MB |
| 1,000 empty tables | 1.280 GiB | 357.5 MB | 197.1 MB |

1,000 tables took 25 s to create (7 s for the first 200). About 0.16 MiB of container memory and
0.05 MB of server memory per empty 20-column table. A shadow of roughly 2,700 tables needs under
0.5 GiB: **go**.

The Developer image allows exactly 2 partitions per database: `PARTITIONS 1` fails with 1504 and
`PARTITIONS 3` with 2633 ("not supported in SingleStore Developer Image Edition"). The shadow script
creates its databases without a `PARTITIONS` clause.

## How the rest was measured

`live-spike` (this directory) is a bin crate with one subcommand per gate; it goes through the fork's
own ADBC layer exactly as dbt does. Credentials come from `~/.cache/dbt-s2/live/ro_user.env` by
environment only; every line it prints passes a redaction of the password (raw and percent-encoded).
Every statement below ran as `dbt_s2_ro` (SELECT on the two fixture databases, nothing else).

```
set -a; source ~/.cache/dbt-s2/live/ro_user.env; set +a
live-spike --driver ~/.cache/dbt-s2/driver/acde89b/libadbc_driver_singlestore.so [--database …] [--ssl-mode …] [--cleartext] <driver|connect|cancel|statements|types|catalog|plans|errors|orphan|extras>
```

Host numbers come from the release build made in `dbt-s2-build:bookworm-1.96` (gates 3, 7, 11) or the
debug build (the rest, and gate 3 a second time; the work is on the Go side). Host: CachyOS, the container on the same machine.

## Gate 1: the driver

`build-driver.sh` (refuses a source tree that is not at `acde89b…` or has local changes):

| Fact | Value |
|---|---|
| Image | `golang:1.26-bookworm` (`sha256:ea47ee45f128…`), Go 1.26.11 (`go.mod` wants ≥ 1.26.5), gcc 12.2.0, glibc 2.36 |
| Build line | inside `go/`: `CGO_ENABLED=1 GOTOOLCHAIN=local GOFLAGS=-mod=readonly go build -buildvcs=false -tags driverlib -buildmode=c-shared -o <out>/libadbc_driver_singlestore.so ./pkg` |
| Time | 27 s cold (missing image layers, 389 MB of modules, 419 MB build cache), 1 s warm |
| File | 54,193,784 bytes, sha256 `c9bf469e61f3201eb8c300be456e2d90b0c97ef06d9133acc3af7e2a534a3788`; a rebuild gives the same hash |
| `ldd` | `linux-vdso.so.1`, `libc.so.6`, `ld-linux-x86-64.so.2`; `NEEDED` is `libc.so.6` only; flags `NODELETE`, `STATIC_TLS` |
| glibc symbol versions | 2.2.5, 2.3.2, 2.32, **2.34** (highest). Bookworm has 2.36, UBI 10.2 has 2.39 |
| Entry point | only `AdbcDriverInit`; the fork names none for SingleStore and the manager falls back to it |

| Load by explicit path (`LoadStrategy::System(Some(path))`) | Result |
|---|---|
| this host, absolute path | Ok, 30 ms first load, 4 ms with the file cached; `select 1` → 1 |
| `redhat/ubi10-minimal:10.2`, spike built in bookworm, `--network host` | Ok, 32 ms (6 ms warm); `select 1` → 1, `10.10.0`, `dbt_s2_ro@%` |
| missing file | `Err`, status `Internal`, vendor code 0, no SQLSTATE: `Error with dynamic library: <path>: cannot open shared object file: No such file or directory` |
| a text file named `.so` | same shape: `…: file too short` |
| an ELF library without the entry point (`libz.so.1`) | same shape: `…: undefined symbol: AdbcDriverInit` |
| a bare name `libadbc_driver_singlestore.so` | host: **Ok**, loaded `/usr/lib/libadbc_driver_singlestore.so`, a different copy (sha256 `74194c79…`, 17 Nov, owned by no package) found by `dlopen`'s system search; UBI: `cannot open shared object file` |
| load A (good) then B (missing) in one process | B returns **Ok** in 0.0 ms |
| load A (missing) then B (good) | B returns A's error, text naming A's path |

Code: `driver.rs` caches `Result<ManagedDriver>` under `(backend, adbc_version, discriminant(load_strategy))`;
the path inside `System(Some(_))` is not part of the key, and errors are cached too. With an extension
and an absolute path, `DriverLibrary::search` `dlopen`s the file directly (a `.toml` manifest beside it is
only consulted for a path without an extension).

Consequence: **pass.** `locate_driver` must hand the fork an absolute, existing path (a bare name can
silently load another driver on the machine), check the file before the first load, and load once per
process. The 2.34 floor is below bookworm and UBI 10.

## Gate 2: connection

### 2a. Profile mapping → `dbt_auth` → driver

Mapping built by hand (`type`, `host`, `port` as number, `user`, `password`, `database`, `schema`,
`threads`, plus the variant's keys), then `auth_for_backend(Backend::SingleStore).configure(&AdapterConfig::new(mapping))`
→ `database::Builder` → `.build(&mut driver)` → `new_connection()`.

| Variant | URI the fork builds (password replaced) | Against this container |
|---|---|---|
| no `ssl_mode` | `mysql://dbt%5Fs2%5Fro:<pw>@127.0.0.1:3306/dbt%5Fs2%5Ffixture` | works |
| `ssl_mode: disabled` | `…/dbt%5Fs2%5Ffixture?tls=false` | works |
| `ssl_mode: preferred` | `…?tls=preferred` | works, without TLS |
| `ssl_mode: required` | `…?tls=skip-verify` | fails at `.build`: status `IO`, vendor code `-2147483648`, no SQLSTATE, `[SingleStore] failed to ping database: TLS requested but server does not support TLS` |
| `ssl_mode: required` + `allow_cleartext_plugin: true` (the team's) | `…?tls=skip-verify&allowCleartextPasswords=true` | same failure |
| `allow_cleartext_plugin: true` alone | none | refused by `dbt_auth` before connecting: `Config("allow_cleartext_plugin requires TLS to be enabled (ssl_mode must be required, verify_ca, or verify_full)")` |
| `ssl_mode: verify_full` | `…?tls=true` | same TLS failure |

This container has no TLS (`@@have_ssl` = 0, `@@ssl_cipher` NULL; `information_schema.session_status`
does not exist, 1146), so the team's combination is **not verified here**.

- User and database are percent-encoded with every non-alphanumeric byte (`_` → `%5F`); the driver accepts it.
- `builder.uri` carries the password in clear in the userinfo. The fork's `Debug` for `database::Builder`
  rebuilds the URL without userinfo and prints `password: Some("*****")`.
- `.build(&mut driver)` already connects (the driver pings in `DatabaseInit`): wrong password,
  unreachable port and TLS errors all surface there, not at `new_connection`.

| Step (host, warm) | Time |
|---|---|
| driver load | 4.1–4.4 ms (30 ms the first time the file is read) |
| `.build` (includes connect and ping) | 0.7–0.9 ms |
| `new_connection` | 0.1–0.2 ms |
| first query `select 1` | 1.2–1.5 ms; next ones 0.9 ms |

### 2b. What `CatalogAdapterFactory::create_adapter` receives

Temporary `eprintln!` of key names in `server/crates/s2-engine/src/client.rs` (reverted), `dbt-s2 corpus`
on a copy of `fixtures/mini_vault`, once without `S2_*` variables and once with dummy ones:

| Key | Kind | Contains `{{` |
|---|---|---|
| `database`, `host`, `password`, `schema`, `user` | string | no |
| `port`, `threads` | number | no |

Same seven keys both times, three calls per compile. No `type` key. Values arrive rendered: a missing
variable comes through as the offline placeholder `dbt_s2_offline` (`environment.rs:13`, read from code),
never as `{{ … }}`.

Consequence: **pass** (without TLS). `ConnectionDetails` must detect placeholders by the variable names
the offline environment filled in (or the value `dbt_s2_offline`), not by braces; the backend comes from
`adapter_type`, not the mapping. The allow-list parser must accept percent-encoded user and database
names. TLS (`required` + cleartext) moves to check-in A. Connect errors come from `.build`.

## Gate 3: cancel from a second thread

`select sleep(30)` on a worker thread that owns the `Box<dyn Statement>` (it is `'static + Send`);
after 1 s the main thread calls `cancel` on the connection. A second connection of the same user
watches `information_schema.processlist`.

| Form | Call | `execute` returns after cancel | Gone from processlist | Afterwards |
|---|---|---|---|---|
| A. `Connection::cancel` from the main thread | Ok, 0.4–1.2 ms | 4.7–5.3 ms | 5.5–6.1 ms | row shows `Sleep`; `select 1` on the same connection works (0.8 ms); the cancelled statement object runs `select 2` fine |
| B1. statement in `Arc<Mutex<_>>` | `try_lock` → `WouldBlock` (the worker holds it during `execute`) | – | – | unusable |
| B2. `Statement::cancel` through an aliased raw pointer (what the fork's `dbt-tracked-stmt` does, unsafe) | Ok, 0.3 ms | 5.9 ms | 7.6 ms | works, but only through unsafe aliasing; in the driver it is the same call (`singlestore.go:850`: statement cancel = connection cancel) |
| B3. either cancel with nothing running | Ok (the driver swallows 1094) | – | – | – |
| C. `KILL QUERY <id> <aggregator id>` from a second connection (`execute_update`) | `Ok(Some(0))`, 0.3 ms: **allowed** for the SELECT-only user on its own connection | 5.9 ms | 7.7 ms | `select 1` works |

What the cancelled call returns: `execute()` itself returns **Ok** (it had been blocked waiting for the
result header and returns right after the cancel, at 1,006 ms); the error comes from the first
`reader.next()` as an `ArrowError`, text only:
`C Data interface error: [singlestore] Error 1317 (70100): Query execution was interrupted`. No ADBC
status, vendor code or SQLSTATE fields survive.

Consequence: **pass** (< 1 s and < 2 s with a wide margin). Use `Connection::cancel` from the owner
thread while the worker owns the statement; there is no safe cross-thread `Statement::cancel`. A
cancel kills whatever runs on that connection. "Cancelled" must be recognised from our own cancel
flag (or `1317` in the text), not from a status.

## Gate 4: statements through the driver

| Statement | Result |
|---|---|
| `select 1; select 2` | refused at `execute`: status `InvalidArguments`, vendor 1064, SQLSTATE `42000`, `[singlestore] [SingleStore] failed to create record reader: failed to execute query: Error 1064 (42000): Additional statements detected after a single query: select 1` |
| `select 1;` | `1` (a trailing semicolon is accepted) |
| `select 1 /*! + 1 */` | `1`, column named `1 /*! + 1 */` |
| `select 1 /*!99999 + 1 */` | `1` |
| `@@session.time_zone, @@sql_mode, current_user(), @@memsql_version` | `SYSTEM`, `STRICT_ALL_TABLES,NO_AUTO_CREATE_USER`, `dbt_s2_ro@%`, `10.10.0` |
| `now(6), utc_timestamp(6)` | equal (the container runs in UTC, so whether the driver's `time_zone='+00:00'` took effect cannot be told here) |
| `set time_zone = '+05:00'` on a session, then `@@session.time_zone` and `now()` (measured later, as admin) | accepted without an error; `@@session.time_zone` stays `SYSTEM` and `now()` does not move. A session time zone has no effect, so the driver's `time_zone='+00:00'` has none either: values come in the server's own zone (`@@system_time_zone`, `UTC` in this container) |
| a second statement on the connection while the first result is open (1 of 400 batches read) | the second runs (33–43 ms) and returns `1`; the first result then **ends silently**: 0 more rows, no error (1,000 of 400,000 delivered). Repeated twice |

Consequence: **pass**. One statement at a time per connection, and a result must be finished, or
cancelled and dropped, before the next `execute` on that connection, or rows are lost without an error.
The two-session design (interactive, metadata) covers it; the port must serialise per session.

## Gate 6: types

`server/fixtures/live/type_probe.json`: per column the `information_schema.columns` type, the Arrow
field from `execute` and from `execute_schema`, and the values of rows 1–3 as exact text.
`execute` and `execute_schema` give identical fields (type, nullability, metadata) for all 45 columns.

| `column_type` | Arrow type | `sql.database_type_name` | Row 1 as text |
|---|---|---|---|
| `int(11)` not null | `Int32`, nullable false | `INT` | `1` |
| `tinyint(1)` (bool) | `Int8` | `TINYINT` | `1` |
| `bit(8)` | `Binary` | `BIT` | `0x00000000000000a5` (8 bytes, big-endian) |
| `tinyint(4)`, `smallint(6)`, `mediumint(9)`, `int(11)`, `bigint(20)` | `Int8`, `Int16`, `Int32`, `Int32`, `Int64` | as declared | minima exact |
| `tinyint(3) unsigned`, `int(10) unsigned`, `bigint(20) unsigned` | `UInt8`, `UInt32`, `UInt64` | `… UNSIGNED` | `18446744073709551615` exact |
| `float`, `double` | `Float32`, `Float64` | `FLOAT`, `DOUBLE` | `3.25`, `1.5e300` |
| `decimal(9,2)`, `(18,4)`, `(38,8)`, `(65,30)` | `Decimal32(9,2)`, `Decimal64(18,4)`, `Decimal128(38,8)`, `Decimal256(65,30)` | `DECIMAL` + `sql.precision`, `sql.scale` | all digits, e.g. `12345678901234567890123456789012345.123456789012345678901234567890` |
| `date` | `Date32` | `DATE` | `2026-12-04`; `1000-01-01` fine |
| `time`, `time(6)` | `Time32(Second)`, `Time64(Microsecond)` | `TIME` + `sql.fractional_seconds_precision` | `23:59:58.123456` |
| `datetime`, `datetime(6)` | `Timestamp(Second, None)`, `Timestamp(Microsecond, None)` | `DATETIME` | `2026-12-04T10:14:03.123456` |
| `timestamp`, `timestamp(6)` | `Timestamp(Second, "UTC")`, `Timestamp(Microsecond, "UTC")` | `TIMESTAMP` | `2026-12-04T10:14:03.654321Z` |
| `year(4)` | `Int16` | `YEAR` | `2026` |
| `char(3)`, `varchar(50)`, `tinytext`, `text`, `mediumtext` | `Utf8` | as declared | `hello, wörld ✓`; 10,000 chars intact |
| `longtext` | `LargeUtf8` | `LONGTEXT` | 10,000 chars |
| `binary(4)`, `varbinary(8)`, `tinyblob`, `blob`, `mediumblob` | `Binary` | as declared | `0x61626364` |
| `longblob` | `LargeBinary` | `LONGBLOB` | hex |
| `JSON` | `LargeUtf8`, `ARROW:extension:name` = `arrow.json` | `JSON` | `{"a":1,"b":[true,null,"x"],"c":{"d":2.5}}` (server-normalised, spaces gone) |
| `bson` | `LargeBinary` | `LONGBLOB` | `0x1500…` |
| `enum(…)`, `set(…)` | `Utf8` | `VARCHAR` | `b`, `x,z` |
| `geographypoint` | `Utf8` | `CHAR` | `POINT(4.35000002 50.85000001)` |
| `geography` (rowstore table) | `Utf8` | `CHAR` | `POLYGON((1.00000000 0.00000000, …))` |
| `vector(3, F32)` | `Binary` | `VARBINARY` | `0x0000c03f0000204000006040` (packed little-endian f32) |

- NULL arrives as an Arrow null; `''` as a valid empty string; an empty binary as a valid 0-byte value.
- Field metadata keys: `sql.column_name`, `sql.database_type_name`, and `sql.precision`/`sql.scale`
  (decimal) or `sql.fractional_seconds_precision` (time types). No schema-level metadata.
- Lost in the Arrow field: `enum`/`set` (→ VARCHAR), `geography*` (→ CHAR), `vector` (→ VARBINARY),
  `bson` (→ LONGBLOB), bool (→ TINYINT). `unsigned` survives.
- Arrow's `ArrayFormatter` in this workspace fails on `Timestamp(_, "UTC")` (a named zone); cast to an
  offset (`+00:00`) formats fine. Cause inferred: arrow built without `chrono-tz`.

Consequence: **pass**. Engine types for hover come from `information_schema.columns` (or a mapping
that keeps `sql.database_type_name`), not from the Arrow type alone. `shape_result_page` must special-case
binary (hex), `Timestamp` with a zone, and long text; the decimal and integer formatters are exact.

## Gate 7: catalog read at size

`dbt_s2_scale`, 1,000 tables × 20 columns, reading `table_schema, table_name, column_name,
ordinal_position, column_type, is_nullable`. Release build, one open connection, three runs each,
median. "First session" is the first process to run each shape (plan compile); "warm" a second process.

| Form | Statements | Rows | Arrow bytes | SQL bytes | Median warm | Median first session |
|---|---|---|---|---|---|---|
| `table_schema = '…'` only | 1 | 20,000 | 1,328,400 | 156 | 19.6 ms | 21.8 ms |
| `table_schema = '…' and table_name in (<1,000>)` | 1 | 20,000 | 1,328,400 | 10,175 | 32.5 ms | 88.2 ms |
| `table_schema = '…' and table_name in (<500>)` | 2 | 20,000 | 1,328,400 | 10,350 | 34.4 ms | 34.7 ms |
| `(table_schema, table_name) in ((…), …)` 500 | 2 | 20,000 | 1,328,400 | 28,314 | 40.3 ms | 53.0 ms |
| existence, `information_schema.tables`, `= and in (<50>)` (45 exist, 5 not) | 1 | 45 | 1,418 | 632 | 1.3 ms | 2.3 ms |
| existence, tuple form, 50 | 1 | 45 | 1,418 | 1,514 | 2.1 ms | 2.8 ms |

Results arrive in batches of 1,000 rows (20 batches here).

Consequence: **pass**; 1,000 tables in well under the 10 s gate. Prefer `table_schema = … and
table_name in (…)` per schema in lists of 500: cheaper than the tuple form and stable on a cold plan
cache.

## Gate 8: plans

Query `select c.region, count(*) as orders, sum(o.amount) as amount from orders o join customers c on
o.customer_id = c.customer_id group by c.region`, unchanged: the plan **broadcasts** `customers`
(est. 50,000 rows) and **repartitions** on `region` for the group by. Files:
`server/fixtures/live/explain_repartition.json`, `explain_repartition.txt`, `profile_repartition.json`.

| Statement (one connection, in order) | What arrives through the driver |
|---|---|
| `EXPLAIN JSON <q>` | one column `EXPLAIN` (`Utf8`), 1 row: one JSON document, 17,299 chars, 17 ms |
| `EXPLAIN <q>` | one column `EXPLAIN` (`Utf8`), 17 rows, one line per row, starting with a `WARNING:` about missing histograms and blank lines, 7 ms |
| `PROFILE <q>` | the query's own result: 7 rows (`region Utf8`, `orders Int64`, `amount Decimal256(40, 2)`), 99 ms |
| `SHOW PROFILE JSON` | one column `PROFILE` (`Utf8`), 1 row: one JSON document, 42,046 chars |
| `SHOW PROFILE` | 19 text rows |
| `SHOW PROFILE JSON` on another connection | status `IO`, vendor 1952, `HY000`, `Profile statistics do not exist for the process/plan or user does not have permission to view them` |

| JSON | Where |
|---|---|
| top level, EXPLAIN | `explain` (array of operator nodes), `info`, `missing_histograms`, `plan_warnings`, `query_info`, `version` |
| top level, PROFILE | `profile` (array), `execution_warnings`, `info`, `mpl_path`, `plan_warnings`, `query_info`, `task_stats_info`, `version`, `warning` |
| operator name | `executor`: `Gather`, `Project`, `HashGroupBy`, `TableScan`, `Repartition`, `ShuffleGroupBy`, `HashJoin`, `HashTableProbe`, `HashTableBuild`, `Broadcast`, `ColumnStoreScan` |
| children | `inputs` (and `subselects`) |
| table | `table` with `db`, `alias`, `index`; internal results appear as `table: "r2"` without `db` |
| estimates | `est_rows`, `est_table_rows`, `est_filtered` — **strings** (`"50000"`) |
| actual rows | `actual_row_count` = `{value, avg, max, maxPartition, stddev}` |
| time | `actual_total_time.value` (milliseconds, unit inferred) |
| flags | `Repartition.shard_key` (list), `Broadcast.distribution` (`tree`), `network_traffic` |

Consequence: **pass**. `PROFILE` and `SHOW PROFILE JSON` must run on the same session; the result of
`PROFILE` must be drained (counted and dropped) first. Parse numbers from strings.

## Gate 9: the SELECT-only user

Worked: connect, `information_schema.columns`/`.tables` reads, preview-style `select`, `execute_schema`,
`EXPLAIN`, `EXPLAIN JSON`, `PROFILE` + `SHOW PROFILE JSON`, cancel of its own query (driver cancel and an
explicit `KILL QUERY <id> <agg>`). Nothing was refused for lack of privilege except reading another
database.

| Case | Where | Status | Vendor | SQLSTATE | Message |
|---|---|---|---|---|---|
| syntax `select from where` | `execute` | `InvalidArguments` | 1064 | `42000` | `[singlestore] [SingleStore] failed to create record reader: failed to execute query: Error 1064 (42000): You have an error in your SQL syntax; … near 'from where' at line 1` |
| unknown column | `execute` | `InvalidArguments` | 1054 | `42S22` | `… Error 1054 (42S22): Unknown column 'no_such_column' in 'field list'` |
| unknown table | `execute` | `NotFound` | 1146 | `42S02` | `… Error 1146 (42S02): Table 'dbt_s2_fixture.no_such_table' doesn't exist` |
| other database | `execute` | `Unauthorized` | 1044 | `42000` | `… Access denied for user 'dbt_s2_ro'@'%!'(MISSING) to database 'no_such_database'` (the driver runs the text through a printf: `%` is mangled) |
| any of the four via `execute_schema` | `execute_schema` | **`Unknown`** | **-2147483648** | **empty** | `[singlestore] Error 1064 (42000): … near 'from where) AS subquery LIMIT 0' at line 1` |
| cancelled | first `reader.next()` | – (an `ArrowError`) | – | – | `C Data interface error: [singlestore] Error 1317 (70100): Query execution was interrupted` |
| wrong password | `.build` | `Unauthenticated` | 1045 | `28000` | `[singlestore] [SingleStore] failed to ping database: Error 1045 (28000): Access denied for user 'dbt_s2_ro'@'localhost' (using password: YES)` |
| port 3399 | `.build` | `IO` | -2147483648 | empty | `[SingleStore] failed to ping database: dial tcp 127.0.0.1:3399: connect: connection refused` |

No error text contained the password (right or wrong) or `mysql://`; the user name appears in the
access-denied messages. `details` is always empty. The connection stays usable after each rejected
statement. A `create table` attempt was not sent (by instruction).

Consequence: **pass**. `WarehouseError::Rejected { code, sqlstate, message }` must parse
`Error NNNN (SSSSS): <message>` out of the text whenever `vendor_code` is `i32::MIN`, which is always
the case for `describe` (check) and for cancel; strip the `[singlestore] … failed to execute query:`
prefix before showing it. The wrapper the driver adds for `execute_schema` is
`SELECT * FROM (<q>) AS subquery LIMIT 0` (seen in the 1064 text); `near '…'` text can include its
`) AS subquery LIMIT 0`.

## Gate 11: client killed mid-query

A child spike process runs `select sleep(60)`; the parent SIGKILLs it after 2.0 s and polls the
processlist every 100 ms from its own connection.

| Point | Processlist |
|---|---|
| kill (t = 2.0 s) | `Query \| 2 \| executing \| select sleep(60)` |
| +1 s … +58 s | the same row, `time` counting up |
| +58.1 s (t = 60.1 s) | row gone: query and connection both |

Consequence: the query lives on to its natural end (here the full 60 s). Measured with `sleep()` only;
that a scanning query behaves the same is **inferred**. The plan's answer stands: a clean shutdown
cancels first; only a resource pool with `QUERY_TIMEOUT` bounds an orphan.

## Extras

| Experiment | Result |
|---|---|
| rows per Arrow batch | always 1,000 (`orders`: 400 batches, 12.95 MB Arrow; `customers`: 50) |
| where a slow statement blocks | in `execute`: `select sleep(2)` returns from `execute` after 2,007 ms, first batch 0.3 ms later; a 4 M-row `count(*)` 744 ms in `execute` |
| full read of `orders × digits` (4 M rows) | 3.9 s |
| drop the reader after one batch, no cancel | `drop` **blocks 662 ms** while the driver drains the rest; the query ends with it |
| `Connection::cancel` first, then drop | cancel 0.4 ms, drop 12.6 ms; `select 1` works afterwards |
| reading on after a cancel | 9,000 more rows, then the 1317 stream error, 10 ms |
| `execute_schema` of a syntax error | status `Unknown`, no code (table above) |
| `execute_schema` of a valid aggregate with `order by` | 2 fields, 9.7 ms |

Consequence: the byte cap, and any other early stop, is implemented as cancel, then drop; a plain
drop costs a full drain. The timeout cannot rely on `execute` returning:
it blocks until the first result arrives, so the timer must run on another thread and cancel.
