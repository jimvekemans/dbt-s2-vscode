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

## problems

A problem that starts inside a `CONFIG` or `CREDENTIALS` clause of a `CREATE PIPELINE` or
`ALTER PIPELINE` statement says which clause it is and nothing of what the clause holds: no part
of the text in the message, in a related place or in a fix. The clause runs from its word to the
next clause (`INTO`, an option, the next `CONFIG` or `CREDENTIALS`) or the end of the statement.
Any other problem of the file says what it says, and so does a string that never ends.

```
`CONFIG` does not read as written. Its text is not shown here, because it may hold a secret.
`CREDENTIALS` does not read as written. Its text is not shown here, because it may hold a secret.
```
