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
