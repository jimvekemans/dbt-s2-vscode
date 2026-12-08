# Procedure and pipeline files: outline, hover, completion

Golden answers for a `.sql` file that creates a procedure, a function or a pipeline (L7, part C).
Tests compare against these blocks verbatim (the text inside each fence). The files below are
written into the `lint_vault` fixture's copy for each test, so `analytics.sat_order` is a table
dbt S2 knows (`hovers.md`, section `model`), and `audit` is a table it does not know. The files
lie outside the folders of models, tests and macros: the server reads them as SQL on their own.
Positions are `line:column-line:column`, 1-based, end exclusive, in the files as shown.

Rules that hold for all of them:

1. **A file is read whole.** With `DELIMITER //` a statement ends at `//` and nowhere else; with
   the usual `;` it ends at the `;` after the `END` that closes the body. The `;` inside a body
   cuts nothing.
2. **One broken body hides nothing else.** A procedure whose body does not read still shows what
   can be read of it, and every other procedure and function of the file shows as usual.
3. **Nothing is guessed.** A type, a table or a program appears only as written in the file. A
   password, a key or any other secret of a pipeline (`CREDENTIALS`, `CONFIG`) is never shown.
4. **The same words everywhere:** a name that is a type, a table or a call has the card it has in
   a model; what only these files have (a parameter, a variable, a procedure of the project, a
   pipeline) has the cards of this file.
5. **A byte order mark at the start of a file is no part of it.** The file reads as the same
   file without the mark: its `DELIMITER` line is read as one, and no problem comes of the mark.

## files

### `procedures/load_orders.sql`

```sql
DELIMITER //

CREATE OR REPLACE PROCEDURE load_orders(batch_id BIGINT) AS
DECLARE
    total DECIMAL(18,2) = 0;
    n INT = 0;
    q QUERY(amount DECIMAL(18,2)) = SELECT amount FROM analytics.sat_order;
BEGIN
    FOR r IN COLLECT(q) LOOP
        total = total + r.amount;
        n += 1;
    END LOOP;
    IF n > 0 THEN
        INSERT INTO audit VALUES (NOW(6), CONCAT('batch ', batch_id, ': ', n, ' orders, ', total));
    END IF;
    ECHO SELECT n AS orders, total AS amount;
END //

CREATE OR REPLACE FUNCTION fee(amount DECIMAL(18,2)) RETURNS DECIMAL(18,2) AS
BEGIN
    RETURN amount * 0.02;
END //

DELIMITER ;
```

### `procedures/reload_orders.sql`

The first body is broken: the parenthesis after `COLLECT(q` is never closed.

```sql
DELIMITER //

CREATE OR REPLACE PROCEDURE reload_orders(batch_id BIGINT) AS
DECLARE
    n INT = 0;
BEGIN
    FOR r IN COLLECT(q LOOP
        n += 1;
    END LOOP;
    ECHO SELECT n AS orders;
END //

CREATE OR REPLACE PROCEDURE clean_orders() AS
BEGIN
    DELETE FROM audit WHERE n = 0;
END //

DELIMITER ;
```

### `procedures/month_end.sql`

It calls the procedure and the function of `procedures/load_orders.sql`.

```sql
DELIMITER //

CREATE OR REPLACE PROCEDURE month_end() AS
DECLARE
    due DECIMAL(18,2) = fee(100);
BEGIN
    CALL load_orders(7);
    ECHO SELECT due AS fee;
END //

DELIMITER ;
```

### `pipelines/orders_feed.sql`

```sql
CREATE OR REPLACE PIPELINE orders_feed AS
LOAD DATA KAFKA '127.0.0.1:9/orders'
BATCH_INTERVAL 2500
MAX_PARTITIONS_PER_BATCH 4
DISABLE OUT_OF_ORDER OPTIMIZATION
INTO TABLE analytics.sat_order
FORMAT JSON
(hub_order_hkey <- hub_order_hkey, amount <- amount, order_ts <- order_ts);
```

### `pipelines/orders_proc.sql`

A pipeline whose target is a procedure.

```sql
CREATE OR REPLACE PIPELINE orders_proc AS
LOAD DATA KAFKA '127.0.0.1:9/orders'
INTO PROCEDURE load_orders
FORMAT JSON;
```

### `procedures/lot_report.sql`

Its `ECHO` returns `n` under its own name.

```sql
CREATE OR REPLACE PROCEDURE lot_report(lot BIGINT) AS
DECLARE
    n INT = 0;
BEGIN
    ECHO SELECT n, lot AS lot_id;
END;
```

### `procedures/trim_audit.sql`

`audit` is a table dbt S2 does not know: `n` there may be the parameter or a column.

```sql
CREATE OR REPLACE PROCEDURE trim_audit(n INT) AS
BEGIN
    DELETE FROM audit WHERE n = 0;
END;
```

### `procedures/run_dynamic.sql`

It runs SQL that it builds from a text.

```sql
CREATE OR REPLACE PROCEDURE run_dynamic(t TEXT) AS
DECLARE
    n BIGINT;
BEGIN
    EXECUTE IMMEDIATE CONCAT('select count(*) from ', t, ' where n > 0') INTO n;
    ECHO SELECT n AS found;
END;
```

### `procedures/audit_note.sql`

It writes a call of itself as a text.

```sql
CREATE OR REPLACE PROCEDURE audit_note(lot INT) AS
BEGIN
    INSERT INTO audit VALUES (NOW(6), CONCAT('CALL audit_note(', lot, ')'));
END;
```

### `procedures/big_orders.sql`

A query that reads `analytics.sat_order`, a table dbt S2 knows, with its columns.

```sql
CREATE OR REPLACE PROCEDURE big_orders(floor_amount DECIMAL(18,2)) AS
BEGIN
    ECHO SELECT order_ts FROM analytics.sat_order WHERE amount > floor_amount;
END;
```

### `procedures/lot_total.sql`

An item of an `ECHO` that is more than the name, and a name in quotes.

```sql
CREATE OR REPLACE PROCEDURE lot_total(lot INT, note INT) AS
BEGIN
    ECHO SELECT lot + 1;
    ECHO SELECT `note`;
END;
```

### `procedures/no_semicolon.sql`

A statement of the body that is not ended.

```sql
CREATE OR REPLACE PROCEDURE no_semicolon() AS
BEGIN
    ECHO SELECT 1
    ECHO SELECT 2;
END;
```

### `procedures/open_begin.sql`

The text ends inside the body.

```sql
CREATE OR REPLACE PROCEDURE open_begin() AS
BEGIN
    IF 1 = 1 THEN
        ECHO SELECT 1;
    END IF;
```

### `procedures/open_if.sql`

An `IF` that no `END IF` closes.

```sql
CREATE OR REPLACE PROCEDURE open_if() AS
BEGIN
    IF 1 = 1 THEN
        ECHO SELECT 1;
END;
```

### `procedures/open_text.sql`

A text that never ends.

```sql
CREATE OR REPLACE PROCEDURE open_text() AS
BEGIN
    ECHO SELECT 'abc;
END;
```

### `pipelines/open_source.sql`

```sql
CREATE OR REPLACE PIPELINE open_source AS
LOAD DATA KAFKA '127.0.0.1:9/orders
INTO TABLE analytics.sat_order;
```

### `procedures/two_procedures.sql`

The first procedure does not end at `//`.

```sql
DELIMITER //

CREATE OR REPLACE PROCEDURE first_one() AS
BEGIN
    ECHO SELECT 1;
END

CREATE OR REPLACE PROCEDURE second_one() AS
BEGIN
    ECHO SELECT 2;
END //

DELIMITER ;
```

### `procedures/open_delimiter.sql`

The last statement does not end at `//`.

```sql
DELIMITER //

CREATE OR REPLACE PROCEDURE only_one() AS
BEGIN
    ECHO SELECT 1;
END
```

### `procedures/object_names.sql`

Words that spell a parameter and name a table, a column, an alias, an index or a routine.

```sql
CREATE OR REPLACE PROCEDURE names_a(tmp INT) AS
BEGIN
    DROP TABLE IF EXISTS tmp;
    CREATE TEMPORARY TABLE tmp (tmp INT);
    INSERT INTO tmp VALUES (tmp);
    TRUNCATE TABLE tmp;
    ECHO SELECT tmp AS v;
    DROP TABLE tmp;
END;

CREATE OR REPLACE PROCEDURE names_b(tmp INT) AS
BEGIN
    ECHO SELECT 1 AS v FROM tmp;
    ECHO SELECT 2 AS v FROM analytics.sat_order tmp;
    ALTER TABLE tmp ADD COLUMN tmp INT;
    ECHO SELECT tmp AS w;
END;

CREATE OR REPLACE PROCEDURE names_c(tmp INT, helper INT) AS
BEGIN
    DROP FUNCTION IF EXISTS tmp;
    SHOW CREATE PROCEDURE tmp;
    DROP PROCEDURE IF EXISTS helper;
    ECHO SELECT tmp AS t, helper AS h;
END;
```

### `procedures/alias_names.sql`

A name that a select list gives to a column without `AS`.

```sql
CREATE OR REPLACE PROCEDURE alias_a(tmp INT) AS
BEGIN
    CREATE TEMPORARY TABLE t1 AS SELECT 1 tmp;
    ECHO SELECT tmp AS v;
END;

CREATE OR REPLACE PROCEDURE alias_b(tmp INT) AS
BEGIN
    ECHO SELECT 1 tmp;
END;

CREATE OR REPLACE PROCEDURE alias_c(tmp INT) AS
DECLARE
    q QUERY(a INT) = SELECT 1 tmp;
BEGIN
    INSERT INTO analytics.sat_order (amount) SELECT 1 tmp;
    ECHO SELECT t.tmp FROM (SELECT 1 tmp) t;
END;

CREATE OR REPLACE PROCEDURE alias_d(tmp INT, a INT) AS
BEGIN
    ECHO SELECT hub_order_hkey tmp FROM analytics.sat_order;
    ECHO SELECT a tmp;
END;
```

### `models/marts/fee_report.sql`

A model of the project that calls the function `fee`; it is no procedure file.

```sql
select fee(amount) as fee from {{ ref('sat_order') }}
```

## outline

The outline (Ctrl+Shift+O) of a procedure file, as the editor nests it: `name | grey text |
range of the whole`. The grey text is left out where it would say the name again. A procedure,
a function or a pipeline holds its parameters, its variables and the blocks and statements of
its body, in the order they are written.

Names, in plain words: a procedure or a function by its name; a parameter or a variable by its
name, grey text `parameter · <type>` or `variable · <type>`; `set <name>` for an assignment, grey
text the assignment as written; `insert into <table>`, `update <table>`, `delete from <table>`;
`call <name>`; `run a query` for a query on its own; `send rows to the caller` for `ECHO` of a
query; `if <condition>`, `else if <condition>`, `else`; `repeat`, `repeat while <condition>`, `for
each <name>`; `case <value>`, `when <value>`; `block` for a nested `BEGIN … END`; `on error
<name>` for a handler; `return <value>`; `leave the loop`, `go to the next round`, `raise an
error`. Any other statement is its first word, in lower case. Grey text is the statement as
written for `send rows to the caller`, `run a query`, `for each`, the three that leave, go on or
raise, and for any other statement; a name or a grey text is cut at 40 characters with `…`.

`procedures/load_orders.sql`:

```
load_orders | procedure | 3:1-17:4
  batch_id | parameter · bigint | 3:41-3:56
  total | variable · decimal(18,2) | 5:5-5:28
  n | variable · int | 6:5-6:14
  q | variable · query(amount decimal(18,2)) | 7:5-7:75
  for each r | FOR r IN COLLECT(q) | 9:5-12:13
    set total | total = total + r.amount | 10:9-10:33
    set n | n += 1 | 11:9-11:15
  if n > 0 | 13:5-15:11
    insert into audit | 14:9-14:99
  send rows to the caller | ECHO SELECT n AS orders, total AS amount | 16:5-16:45
fee | function · returns decimal(18,2) | 19:1-22:4
  amount | parameter · decimal(18,2) | 19:32-19:52
  return amount * 0.02 | 21:5-21:25
```

`procedures/reload_orders.sql`: the broken body still shows what is written; the second
procedure shows whole.

```
reload_orders | procedure | 3:1-11:4
  batch_id | parameter · bigint | 3:43-3:58
  n | variable · int | 5:5-5:14
  for each r | FOR r IN COLLECT(q | 7:5-9:13
    set n | n += 1 | 8:9-8:15
  send rows to the caller | ECHO SELECT n AS orders | 10:5-10:28
clean_orders | procedure | 13:1-16:4
  delete from audit | 15:5-15:34
```

The problem of the broken body is the only one of the file, and it lies in the first procedure:
line 7, where the parenthesis is not closed. The second procedure has none.

### The outline of a pipeline

A pipeline shows its source, its options and its target table, in the order they are written.
The source says its kind and where it reads from, as written; the options are in plain words:
`batch interval` (grey text `<n> milliseconds`), `most partitions per batch`, `most retries per
partition`, `most offsets per partition`, `resource pool`, `out-of-order optimization` (`on` or
`off`) and `transform` (the program it runs); the target says `table` or `procedure` and its name.
**A secret is never shown:** `CONFIG` and `CREDENTIALS` of a source are read and left out, in the
outline, in a hover and in a list.

`pipelines/orders_feed.sql`:

```
orders_feed | pipeline | 1:1-8:75
  source | kafka 127.0.0.1:9/orders | 2:11-2:37
  batch interval | 2500 milliseconds | 3:1-3:20
  most partitions per batch | 4 | 4:1-4:27
  out-of-order optimization | off | 5:1-5:34
  target | table analytics.sat_order | 6:1-6:31
```

## hover

Cards for hover (`hovers.md` has the rules: the first line says what the thing is, every file
named is a link, nothing is guessed). A link is shown as `[name]`, as there. Unless a case says
otherwise the file is `procedures/load_orders.sql`.

A parameter, on its definition and on every use: its type and where it is declared. The line
number is a link to the name where it is declared.

`batch_id` in line 14, `CONCAT('batch ', batch_id, ...`:

````
**batch_id** · parameter of load_orders · bigint

Declared on [line 3]
````

A variable: its type, what it starts as when the file says, and where it is declared. `total` in
line 10, `total = total + r.amount`:

````
**total** · variable in load_orders · decimal(18,2)

Starts as `0`

Declared on [line 5]
````

A variable that holds a query, `q` in line 9, `COLLECT(q)`:

````
**q** · variable in load_orders · query(amount decimal(18,2))

Starts as `SELECT amount FROM analytics.sat_order`

Declared on [line 7]
````

The variable of a loop has no type that anyone wrote, so the card has none: `r` in line 10,
`r.amount`:

````
**r** · loop variable in load_orders

Takes each value of `COLLECT(q)`

Declared on [line 9]
````

A parameter of a function, `amount` in line 21, `RETURN amount * 0.02`:

````
**amount** · parameter of fee · decimal(18,2)

Declared on [line 19]
````

What is not a name of the routine has no card of this kind: `amount` in `r.amount` (a field of
the row) and in `SELECT amount` (a column), the word `batch` inside the text `'batch '`, and
`fee` in `AS fee` in `procedures/month_end.sql` (an alias, no call).

A table dbt S2 knows, `analytics.sat_order` in line 7, has the card a model shows for that table
(`hovers.md`, section `model`): the same words, the same links. A table it does not know, `audit`
in line 14, has no card.

A function of SingleStore keeps its card in a body (`hovers.md`, section `function`): `CONCAT` in
line 14 starts as

````
**concat**(
````

A call of a procedure or function that a file of the workspace creates: its signature, what kind
of thing it is and the file, a link. `load_orders` in `procedures/month_end.sql`, line 7,
`CALL load_orders(7)`:

````
**load_orders**(batch_id bigint) · procedure · [procedures/load_orders.sql]
````

`fee` in `procedures/month_end.sql`, line 5, `fee(100)`:

````
**fee**(amount decimal(18,2)) · function · [procedures/load_orders.sql]

Returns decimal(18,2).
````

The same cards on the names where the file creates them: `load_orders` in line 3 and `fee` in
line 19 of `procedures/load_orders.sql`. A call of a name that no file creates, and that
SingleStore does not have, has no card.

The target table of a pipeline, `analytics.sat_order` in line 6 of `pipelines/orders_feed.sql`,
has the card a model shows for that table, as in a procedure. Nothing else of a pipeline has a
card.

## completion

Lists for completion in the body of a procedure or function (`completions.md` has the rules and
the form: `label | grey text | what is inserted`, the last left out when the label is inserted).
The file is `procedures/load_orders.sql`, changed in the editor and **not saved**; `▮` is the cursor.
The line numbers are those of the saved file; a line typed new comes after the line named.

Rules that hold for every list in a body:

1. **The names of the routine come first, the nearest first:** the variable of a loop the cursor
   is in, then the variables of the innermost block, then those of the blocks around it, then the
   parameters. A variable is in scope from the end of its declaration, and a loop variable only
   inside its loop.
2. **A name of the routine is offered where a value can be written:** at the start of a
   statement, after an operator, in the condition of an `IF`, after `=` in a declaration. Not
   after a finished value, not after a dot, not where a table or a new name is written, not inside
   a text, a comment or a number. A word of the procedural language (`if`, `loop`, `declare`) is
   not offered.
3. **Inside a query the rest is what a model's query gets at that place:** after the names of the
   routine comes exactly the list the same query gets in a scratch file, with the same order and
   the same words. Where no name of the routine can be written, the list is that list alone.

A new line after line 11, inside the loop, `        ▮`:

```
r | loop variable
total | variable · decimal(18,2)
n | variable · int
q | variable · query(amount decimal(18,2))
batch_id | parameter · bigint
```

A new line after line 16, outside the loop, `    ▮`:

```
total | variable · decimal(18,2)
n | variable · int
q | variable · query(amount decimal(18,2))
batch_id | parameter · bigint
```

Line 13 retyped as `    IF n > ▮ THEN`: the same four names.

Line 16 retyped as `    ECHO SELECT amount FROM analytics.sat_order WHERE amount > ▮;`: the four names of the
list above, then the list of `select amount from analytics.sat_order where amount > ▮` in a
scratch file, which begins with the columns of the table.

Line 16 retyped as `    ECHO SELECT amount FROM ▮;`: no name of the routine, only the list of
`select amount from ▮` in a scratch file.

Nothing is offered after a dot, `    total = r.▮;`, nor in a text, `CONCAT('batch ▮'` in line 14, nor
after a finished value, `    total = total ▮;`, nor in the head of an `IF`, `ELSIF`, `WHILE` or `WHEN`,
`    IF n > 0 ▮ THEN`.

Line 7 retyped as `    q QUERY(amount DECIMAL(18,2)) = SELECT amount FROM analytics.sat_order WHERE amount > ▮;`:
only what is declared above it, then the list of the query.

```
total | variable · decimal(18,2)
n | variable · int
batch_id | parameter · bigint
```

In the function, a new line after line 20, `    RETURN ▮;`:

```
amount | parameter · decimal(18,2)
```

The card beside a name of the routine in the list is the card of its hover (section `hover`),
word for word.

### Pipelines

In a pipeline the list is the words that fit the place, and in the list of columns the columns of
the target table. The file is `pipelines/orders_feed.sql`, changed and not saved. Where a word is
written already it is not offered again.

A new line after line 5, between the options and `INTO`, `▮`: `INTO` first, then the options not
written yet, then what to do with a row that does not load.

```
into table | keyword | into table $1
into procedure | keyword | into procedure $1
max_retries_per_batch_partition | pipeline option | max_retries_per_batch_partition $1
max_offsets_per_batch_partition | pipeline option | max_offsets_per_batch_partition $1
replace | keyword
ignore | keyword
skip duplicate key errors | keyword
skip all errors | keyword
```

Line 7 retyped as `▮`, after the target table:

```
format json | keyword
format avro | keyword
format parquet | keyword
fields terminated by | keyword | fields terminated by '$1'
lines terminated by | keyword | lines terminated by '$1'
ignore lines | keyword | ignore $1 lines
set | keyword | set $1 = $2
on duplicate key update | keyword | on duplicate key update $1 = $2
```

Line 8 retyped as `(▮`, in the list of columns: the columns of the target table, as in a query
that reads it.

```
hub_order_hkey | char(32) · sat_order
amount | decimal(18,2) · sat_order
order_ts | datetime(6) · sat_order
```

Line 8 retyped as `(hub_order_hkey <- hub_order_hkey, ▮`: the columns not written in the list yet.

```
amount | decimal(18,2) · sat_order
order_ts | datetime(6) · sat_order
```

After `SET`, `... (hub_order_hkey <- hub_order_hkey) SET ▮`, all the columns of the target table are
offered again, as above.

Nothing is offered after `<-` (`(amount <- ▮`), inside the text of the source
(`'127.0.0.1:9/orders▮'`), after `LOAD DATA`, or after `INTO TABLE`; and no column is offered for
a target that dbt S2 does not know.

## definition and references

Go to definition (F12) and find all references (Shift+F12) on the names of a routine. An answer is
a list of places, `file line:column-line:column`, 1-based, end exclusive: the files by path, the
places of a file in the order they are written. The files are the four of the section `files`
and `pipelines/orders_proc.sql`, saved, unless a case says they are open.

1. **A parameter, a variable or the variable of a loop** has one definition: the name where it is
   declared, in its routine. Its references are that place and every place of the routine where
   the name reads it: where hover shows its card (rule 4 at the top), and in no other routine,
   whatever it spells there. A name in a query that reads a table may be a column of that table; it is
   listed all the same, as its card is shown there.
2. **A routine that a file of the workspace creates** has one definition per file that creates
   it: its name there. Its references are the definitions and every call: `CALL`, a call
   `name(...)`, `INTO PROCEDURE name` of a pipeline, and the name after `PROCEDURE` or
   `FUNCTION` where a statement drops it or shows it; in the `.sql` files of the workspace, as
   typed in the files that are open. A word that only spells the name (`AS fee`) is no call.
3. **Nothing else has a definition**: a field (`r.amount`), a column, a word inside a text, a
   keyword, a table. The answer is empty.

4. **A word that names an object by its place is never the name of a parameter or a variable**:
   the name after `TABLE`, `VIEW`, `INDEX`, `PROCEDURE`, `FUNCTION` and `CALL`; the table of an
   `INSERT INTO`, `FROM`, `JOIN` and `UPDATE`, and the alias after it; the name of a CTE; and
   every word of a `CREATE`, `ALTER`, `DROP`, `TRUNCATE`, `SHOW`, `GRANT`, `DESCRIBE` or `USE`
   statement up to its query, the columns it defines among them; and the bare alias of an item of
   a select list, the last word of an item that is more than one word and has no `AS`
   (`SELECT 1 tmp`). In `procedures/object_names.sql` only the places below are the parameter
   `tmp` and the variable `helper`.

```
`tmp`, in `names_a`
procedures/object_names.sql 1:37-1:40
procedures/object_names.sql 5:29-5:32
procedures/object_names.sql 7:17-7:20
```

```
`tmp`, in `names_b`
procedures/object_names.sql 11:37-11:40
procedures/object_names.sql 16:17-16:20
```

```
`tmp`, in `names_c`
procedures/object_names.sql 19:37-19:40
procedures/object_names.sql 24:17-24:20
```

```
`helper`, in `names_c`
procedures/object_names.sql 19:46-19:52
procedures/object_names.sql 24:27-24:33
```

```
`tmp`, in `alias_a`
procedures/alias_names.sql 1:37-1:40
procedures/alias_names.sql 4:17-4:20
```

Without the declaration, `includeDeclaration` false, the references leave out the definitions.

Definition, the place the cursor is on → the answer:

```
batch_id, line 14 (CONCAT('batch ', batch_id) → procedures/load_orders.sql 3:41-3:49
batch_id, line 3, where it is declared → procedures/load_orders.sql 3:41-3:49
total, line 10, either of the two → procedures/load_orders.sql 5:5-5:10
n, line 16 (ECHO SELECT n AS orders) → procedures/load_orders.sql 6:5-6:6
q, line 9 (COLLECT(q)) → procedures/load_orders.sql 7:5-7:6
r, line 10 (r.amount) → procedures/load_orders.sql 9:9-9:10
amount, line 21 (RETURN amount) → procedures/load_orders.sql 19:32-19:38
load_orders, month_end.sql line 7 (CALL load_orders(7)) → procedures/load_orders.sql 3:29-3:40
fee, month_end.sql line 5 (fee(100)) → procedures/load_orders.sql 19:28-19:31
load_orders, load_orders.sql line 3, where it is created → procedures/load_orders.sql 3:29-3:40
load_orders, orders_proc.sql line 3 (INTO PROCEDURE load_orders) → procedures/load_orders.sql 3:29-3:40
```

No definition: in `procedures/load_orders.sql` `amount` in `r.amount` (line 10, a field), `amount` in
`SELECT amount` (line 7, a column of the table) and in `total AS amount` (line 16, an alias), `batch`
in the text `'batch '` (line 14), `audit` (line 14); in `procedures/month_end.sql` `fee` in `AS fee`
(line 8) and the word `CALL` (line 7).

References, with the declaration:

```
`total`
procedures/load_orders.sql 5:5-5:10
procedures/load_orders.sql 10:9-10:14
procedures/load_orders.sql 10:17-10:22
procedures/load_orders.sql 14:92-14:97
procedures/load_orders.sql 16:30-16:35
```

```
`n`, in `load_orders`
procedures/load_orders.sql 6:5-6:6
procedures/load_orders.sql 11:9-11:10
procedures/load_orders.sql 13:8-13:9
procedures/load_orders.sql 14:76-14:77
procedures/load_orders.sql 16:17-16:18
```

```
`r`
procedures/load_orders.sql 9:9-9:10
procedures/load_orders.sql 10:25-10:26
```

`amount` of `fee`: the `amount` of `load_orders` (a field, a column, an alias) is another name.

```
`amount`, in `fee`
procedures/load_orders.sql 19:32-19:38
procedures/load_orders.sql 21:12-21:18
```

```
`load_orders`
pipelines/orders_proc.sql 3:16-3:27
procedures/load_orders.sql 3:29-3:40
procedures/month_end.sql 7:10-7:21
```

```
`fee`
procedures/load_orders.sql 19:28-19:31
procedures/month_end.sql 5:25-5:28
```

Without the declaration, `batch_id` has `procedures/load_orders.sql 14:60-14:68` and `fee` has
`procedures/month_end.sql 5:25-5:28`.

A call in a model or a macro is listed and followed too: with `models/marts/fee_report.sql` in
the project, the references of `fee` are `models/marts/fee_report.sql 1:8-1:11`, then the two
above.

A file that is open is read as typed: a call typed into `procedures/month_end.sql` and not saved
is a reference of `load_orders`, and one deleted there is none.

## rename

F2 on a name of a routine. What it renames, and how far:

| The cursor is on | What is renamed | How far |
|---|---|---|
| a parameter, a variable or the variable of a loop, where declared or read | that name | its routine |
| the name of a procedure or function, where created or called | the routine | the `.sql` files of the workspace that are no file of the project's models, macros, tests, snapshots or analyses, and the pipelines among them |
| anything else: a field, a column, a table, a keyword, a word in a text | nothing | `There is no name here to rename.` |

The places of a name are the references of the section above, with these differences. A name in
a query that reads tables is a place only when it is shown that none of them has a column of that
name: each table named with its database, known to dbt S2, with all its columns known. Until
then the rename is refused. A select item of an `ECHO` that is only the name keeps its column:
the caller reads it under the old name, so the item gains `AS` and the old name. A name written
in quotes, or inside a text of a routine that runs SQL it builds from texts, is never changed.

**A change is proven before it is offered.** Every file it touches is read again with the edits.
Each name must read what it read before, and no word that was not the name may read it now; the
routines, their parameters and variables, and the calls must be what they were. A change inside
one routine is applied at once. A rename of a routine leaves the file: the editor's preview opens
first. A file that is open is changed as it is typed, saved or not.

`total` in line 10 of `procedures/load_orders.sql`, to `grand_total`:

```
Rename the variable total to grand_total in procedures/load_orders.sql

  5 edits in 1 file

Proven: the routine was read again with the edits. Every name reads what it read before, and no
other word reads the new one.

procedures/load_orders.sql
   5:5    total → grand_total
  10:9    total → grand_total
  10:17   total → grand_total
  14:92   total → grand_total
  16:30   total → grand_total
```

The other names of `procedures/load_orders.sql`: a title, then each edit as `line:column old →
new`. The words of the title are `the parameter`, `the variable` and `the loop variable`; the last
is the `amount` of `fee`, and the `amount` of `load_orders` stays.

```
Rename the parameter batch_id to lot_id in procedures/load_orders.sql
   3:41   batch_id → lot_id
  14:60   batch_id → lot_id

Rename the variable n to cnt in procedures/load_orders.sql
   6:5    n → cnt
  11:9    n → cnt
  13:8    n → cnt
  14:76   n → cnt
  16:17   n → cnt

Rename the loop variable r to item in procedures/load_orders.sql
   9:9    r → item
  10:25   r → item

Rename the parameter amount to base in procedures/load_orders.sql
  19:32   amount → base
  21:12   amount → base
```

A select item of an `ECHO` that is only the name, in `procedures/lot_report.sql`, `n` to
`row_count`, keeps its column:

```
Rename the variable n to row_count in procedures/lot_report.sql

  2 edits in 1 file

Proven: the routine was read again with the edits. Every name reads what it read before, and no
other word reads the new one.

procedures/lot_report.sql
   3:5    n → row_count
   5:17   n → row_count AS n                                       the caller reads the column as n
```

The `AS` is written as the `ECHO` is: in a file in lower case, `echo select row_count as n, ...`.

In a query that reads tables of dbt S2, `floor_amount` of `procedures/big_orders.sql` to
`min_amount` (`sat_order` has no column of either name):

```
Rename the parameter floor_amount to min_amount in procedures/big_orders.sql
   1:40   floor_amount → min_amount
   3:66   floor_amount → min_amount
```

Words that name an object are never changed (section `definition and references`, rule 4).
`tmp` to `zz` in `names_a`, `names_b` and `names_c` of `procedures/object_names.sql`, and
`helper` to `aid` in `names_c`:

```
Rename the parameter tmp to zz in procedures/object_names.sql
   1:37   tmp → zz
   5:29   tmp → zz
   7:17   tmp → zz

Rename the parameter tmp to zz in procedures/object_names.sql
  11:37   tmp → zz
  16:17   tmp → zz

Rename the parameter tmp to zz in procedures/object_names.sql
  19:37   tmp → zz
  24:17   tmp → zz

Rename the parameter helper to aid in procedures/object_names.sql
  19:46   helper → aid
  24:27   helper → aid
```

A name that stands where a select list gives a name to a column, without `AS`, is refused:
what the name is renamed to would rename that column, and what reads it. In any statement, an
`ECHO`, a `CREATE TABLE ... AS SELECT`, an `INSERT ... SELECT`, a subquery, the value of a
declaration. The first such place of the routine is told:

```
tmp at procedures/alias_names.sql:3:43 names a column that a query returns without AS: write AS before it first.
tmp at procedures/alias_names.sql:9:19 names a column that a query returns without AS: write AS before it first.
tmp at procedures/alias_names.sql:14:31 names a column that a query returns without AS: write AS before it first.
tmp at procedures/alias_names.sql:22:32 names a column that a query returns without AS: write AS before it first.
```

A change that edits such a word is not proven, whoever wrote it: the files are read again, and
the words that name objects must be what they were. The same change with an edit at `DROP TABLE
tmp` on line 8 of `names_a`:

```
After the rename, names_a would not return what it returned before, at procedures/object_names.sql:8:16.
```

A routine, `load_orders` to `load_all`: where it is created, every call, and the pipeline that
reads into it. `AS fee` in `procedures/month_end.sql` is no call and stays. A routine that
`models/marts/fee_report.sql` calls is another case (below).

```
Rename the procedure load_orders to load_all

  3 edits in 3 files

Proven: 3 files were read again with the edits. Every call reads the routine it read before.

pipelines/orders_proc.sql
   3:16   load_orders → load_all

procedures/load_orders.sql
   3:29   load_orders → load_all

procedures/month_end.sql
   7:10   load_orders → load_all
```

`fee` to `fee_for` is the same change for a function (`Rename the function fee to fee_for`), in a
workspace without `models/marts/fee_report.sql`: `procedures/load_orders.sql` 19:28 and
`procedures/month_end.sql` 5:25.

Refused. Nothing is changed and the sentence is the whole answer. `{x}` is filled in.

`batch_id` to `n`, a name that `load_orders` has:

```
load_orders already has a parameter or variable n.
```

`n` of `procedures/reload_orders.sql`, whose body does not read (section `problems`). The line is
the one of the problem the file shows:

```
procedures/reload_orders.sql has an error on line 7. Fix it first: a rename is only proven on a procedure or function that is read without one.
```

`total` to `amount`: the `amount` of the query on line 7 of `procedures/load_orders.sql` would read
the variable. `floor_amount` to `amount` in `procedures/big_orders.sql`: the table has that column.

```
After the rename, amount at procedures/load_orders.sql:7:44 would read the variable amount of load_orders instead.
After the rename, amount at procedures/big_orders.sql:3:66 could be a column of sat_order.
```

`n` of `procedures/trim_audit.sql`, where a table dbt S2 does not know is read:

```
n at procedures/trim_audit.sql:3:29 could be the parameter n of trim_audit or a column of audit: a rename cannot tell which.
```

`n` of `procedures/run_dynamic.sql`, a name inside a text of a routine that runs SQL it builds from
texts, and `audit_note` in the text of `procedures/audit_note.sql` that calls it:

```
n is written inside a text at procedures/run_dynamic.sql:5:66: a rename does not follow SQL that is built from a text. Change that text by hand first.
audit_note is written inside a text at procedures/audit_note.sql:3:52: a rename does not follow SQL that is built from a text. Change that text by hand first.
```

`lot` of `procedures/lot_total.sql`, in an item that `ECHO` returns under its text, and `note`,
written in quotes:

```
lot at procedures/lot_total.sql:3:17 is part of a column that ECHO returns under the text of its item: write a name for the column with AS first.
note is written in quotes at procedures/lot_total.sql:4:17, where a rename does not change it. Write it without quotes first.
```

`fee`, which `models/marts/fee_report.sql` calls:

```
fee is also called in models/marts/fee_report.sql:1:8, which is no procedure file: a rename changes procedure files only. Write the new name there first, then rename.
```

`load_orders` to a name that a routine has, and `fee` to a function of SingleStore:

```
There is a procedure or function month_end already.
concat is a function of SingleStore.
```

The sentences of a rename inside a file that are the same as for a model: `{new}` is not a name dbt S2
writes, `{new}` is a reserved word of SingleStore, `{name}` is its name already.

## problems

The problems a procedure, function or pipeline file shows, as the editor shows them. A problem is
`severity place message`, then its related places, `related place message`; the place is
`line:column-line:column` as everywhere above. Each block starts with the file.

A problem that starts inside a `CONFIG` or `CREDENTIALS` clause of a `CREATE PIPELINE` or
`ALTER PIPELINE` statement says which clause it is and nothing of what the clause holds: no part
of the text in the message, in a related place or in a fix. The clause runs from its word to the
next clause (`INTO`, an option, the next `CONFIG` or `CREDENTIALS`) or the end of the statement.

```
`CONFIG` does not read as written. Its text is not shown here, because it may hold a secret.
`CREDENTIALS` does not read as written. Its text is not shown here, because it may hold a secret.
```

Where a body or a statement of these files is broken in one of the ways below, the sentence says
what is wrong, where it started and what to write, in the words of `errors.md`. Any other break
keeps what the parser says, and so does the same break in a model or a scratch statement that is
no procedure, function or pipeline: `select 'abc` there is `SQL syntax error: Unterminated string
literal`. One problem per broken statement, at the place a person would look.

A `;` is missing between two statements of a body: the place is the last word before the gap, as
for a comma.

```
procedures/no_semicolon.sql
error 3:17-3:18 A `;` is missing after `1`.
```

The text ends inside a body. The place is the last word, the related place the word that opened
what is not closed; the nearest opener is told, as it is written, and the closing is `END` for a
`BEGIN` or a `CASE`, `END IF` for an `IF` and `END LOOP` for a loop, in the case of the opener
(`begin` wants `end`).

```
procedures/open_begin.sql
error 5:11-5:12 Expected `END` at the end: the `BEGIN` on line 2 is not closed.
  related 2:1-2:6 This `BEGIN` is not closed.
```

```
procedures/open_if.sql
error 5:1-5:4 Expected `END IF` at the end: the `IF` on line 3 is not closed.
  related 3:5-3:7 This `IF` is not closed.
```

A parenthesis of a body that is not closed has the sentence of any other statement:

```
procedures/reload_orders.sql
error 11:1-11:4 Expected `)` at the end: the `(` on line 7 is not closed.
  related 7:21-7:22 This `(` is not closed.
```

A text that never ends. The place is the quote that opens it; the sentence names the quote, which
is `'` or `"` for a text and a backtick for a name.

```
procedures/open_text.sql
error 3:17-3:18 This `'` starts a text that never ends. Write a closing `'` where it ends.
```

```
pipelines/open_source.sql
error 2:17-2:18 This `'` starts a text that never ends. Write a closing `'` where it ends.
```

With `DELIMITER //` a statement ends at `//` and nowhere else. When the next statement starts
before that, the place is the word that starts it, and the related place is the `//` of the
`DELIMITER` line:

```
procedures/two_procedures.sql
error 8:1-8:7 Expected `//` before `CREATE`: after `DELIMITER //` on line 1, a statement ends at `//`.
  related 1:11-1:13 A statement ends at this `//`.
```

When the text ends before the last statement reaches `//`, and the statement reads as it is, the
problem is a warning: the statement may never be sent. The place is its last word.

```
procedures/open_delimiter.sql
warning 6:1-6:4 Expected `//` at the end: after `DELIMITER //` on line 1, a statement ends at `//`.
  related 1:11-1:13 A statement ends at this `//`.
```

A file that sets no `DELIMITER`, or sets it back to `;`, has no such problem.
