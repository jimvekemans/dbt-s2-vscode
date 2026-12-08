# Format: `sqlfmt` writes the layout, dbt S2 proves nothing else changed

Golden files and texts for formatting (L3). dbt S2 has no formatter of its own. It hands the text
on screen to the `sqlfmt` the team already runs before every commit, and puts the result back as
one edit, but only after checking that the result differs from the text in layout alone. A result
that fails the check is never applied.

The golden pair is `server/fixtures/edit/format/before.sql` and `after.sql`. `after.sql` is what
sqlfmt 0.30.0 (with its Jinja formatting installed) really writes for `before.sql` with default
settings; it was not written by hand. Tests that have no `sqlfmt` use the pair as it is.

## What counts as layout

Compared are the words of the SQL, the comments and the Jinja tags, in order. Between the two
texts these may differ, and nothing else:

1. **White space and line breaks,** everywhere outside strings.
2. **Upper and lower case** of SQL words that are not in quotes or backticks, with the two
   exceptions under "Case that matters on SingleStore".
3. **A comment may be wrapped:** a run of comments that follow each other is the same when its
   words are the same in the same order. `before.sql` line 3 becomes two lines in `after.sql`.
4. **A comment may move past words of its statement:** `sqlfmt` puts a comment that stands
   between two words at the end of the line (`select /* keep */ 1` becomes
   `select 1  /* keep */`). Every comment must still be there with the same words, and the
   comments keep their order among themselves. Three kinds must stay between the same two
   words, because something reads them: `/*! … */` (SingleStore runs what is inside; measured:
   `select 1 /*! + 1 */` gives 2), `/*+ … */` (a hint) and a comment that holds a Jinja tag (dbt
   renders it).
5. **Inside a Jinja tag:** white space, the kind of quote around a string (`'x'` and `"x"`), and
   a comma added before a closing bracket. `before.sql` lines 1 and 2 become `after.sql` lines
   1 to 9: the same call, other quotes, one more comma.
6. **White space that Jinja removes anyway:** on the side of a tag that carries a `-`
   (`{%- … -%}`), white space and line breaks are layout.

Two changes look like layout and are not, and are refused: `--@x` written as `-- @x` (measured:
SingleStore reads `--` as a comment only when white space follows, so `5 --1` is 6), and white
space added between two tags, or a tag and a word, that stood glued together on a side without
a `-`. Jinja keeps that space, so the SQL gets one it did not have; where it lands (inside a
name, inside a string) is only known after rendering, so every such space is refused.

Everything else is a change: another word, another number, another string, a word or comment or
tag that is gone or new, another order, another argument in a Jinja call.

## Case that matters on SingleStore

Measured on 10.10: the names of tables, CTEs and table aliases are told apart by case
(`with Abc as (…) select … from abc` is refused); the names of columns are not. `sqlfmt` writes
every name that is not in backticks in lower case. Inside one file that is harmless for a CTE or
an alias, because the definition and every use change together. It is not harmless in two cases,
and both are refused:

- A table that is not defined in the file (a name after `from`, `join`, `into`, `update` or
  `table` that is no CTE of the file) would change case.
- A name would change case while a Jinja tag of the file still spells it the old way.

## Refused, with what the user reads

The message is one line. It starts the same way every time and says what would change at the
first place that differs. A message about a result that was not applied ends by saying the file
is unchanged; a message about `sqlfmt` not being found or not answering does not need to. Line
numbers are those of the text on screen.

`sqlfmt`'s result has another word (a hand-made wrong result in which the `amount` of line 12 became `amont`):

```
Not formatted: sqlfmt's result would change more than the layout (line 12: `amount` became `amont`). The file is unchanged.
```

Something is gone (the comment `/* how many */` removed from the result):

```
Not formatted: sqlfmt's result would change more than the layout (line 11: `/* how many */` is gone). The file is unchanged.
```

Something is new (a `distinct` added after `select`):

```
Not formatted: sqlfmt's result would change more than the layout (line 10: `distinct` is new). The file is unchanged.
```

A Jinja call changed (`chunks=4` became `chunks=40`):

```
Not formatted: sqlfmt's result would change more than the layout (line 2: `chunks=4` became `chunks=40`). The file is unchanged.
```

A table name would change case (`from RawVault.Orders` in the text):

```
Not formatted: sqlfmt would write the table `RawVault.Orders` as `rawvault.orders`, and SingleStore tells the two apart. Put the name in backticks to keep it. The file is unchanged.
```

A name would change case that a Jinja tag still spells the old way (`… as T` and
`{{ col('T.amount') }}` in the text):

```
Not formatted: sqlfmt would write `T` as `t`, but a Jinja tag on line 7 still says `T`, and SingleStore tells the two apart. The file is unchanged.
```

A CTE would get the name of a table the file reads (`with Orders as (…)` beside `from orders`):

```
Not formatted: sqlfmt would write the CTE `Orders` as `orders`, the name of a table this file reads, and SingleStore tells the two apart. The file is unchanged.
```

`sqlfmt` itself refuses the file. After the colon comes what it says went wrong: the text after
its own `sqlfmt encountered an error:`, or else the last line it wrote.

```
Not formatted: sqlfmt could not read this file: {its message}
```

Two of its messages tell a person nothing to act on, and `sqlfmt` writes them as they are:
`RecursionError: maximum recursion depth exceeded` for a file too big or too nested for it, and
`Could not parse SQL at position 8: …` for text it cannot read (here `select 1 \g`). They get a
reason of dbt S2's first, then `sqlfmt said:` and the first line `sqlfmt` wrote, as it wrote it:

```
Not formatted: sqlfmt gave up on this file, which is too big or too deeply nested for it. The file is unchanged. sqlfmt said: RecursionError: maximum recursion depth exceeded
```

```
Not formatted: sqlfmt cannot read some of the text in this file. The file is unchanged. sqlfmt said: Could not parse SQL at position 8: '\g'
```

`sqlfmt` was not found (after the colon: every place that was tried, in order):

```
Not formatted: dbt S2 formats with sqlfmt and found none (tried: sqlfmt on your PATH). Install it, or set dbtS2.format.sqlfmtPath.
```

`sqlfmt` did not finish. By hand it gets 10 seconds, on save 3 (the team's largest file takes
under half a second):

```
Not formatted: sqlfmt did not answer within 10 seconds.
```

```
Not formatted: sqlfmt did not answer within 3 seconds. Format Document gives it 10.
```

The program could not be started, and the two cases in which dbt S2 cannot do its own check:

```
Not formatted: dbt S2 could not start {program}: {reason}. The file is unchanged.
```

```
Not formatted: dbt S2 cannot read the SQL of this file, so it cannot check sqlfmt's result. The file is unchanged.
```

```
Not formatted: dbt S2 cannot read sqlfmt's result, so it cannot check it. The file is unchanged.
```

## Where the message shows

- **Format Document** (Shift+Alt+F), asked for by hand: a notification with the message.
- **Format on save:** no notification, the save goes through with the text as typed. The status
  bar entry shows a warning sign and its tooltip holds the message until the file is formatted
  or closed. VS Code itself waits for a formatter as long as it takes (seen in 1.149: no limit,
  a notice with Skip after five seconds), so the limit is dbt S2's own: after 3 seconds the
  save goes through unformatted.
- The command line (`dbt-s2 format <file> --check`) prints the message after the file's path and
  exits 1.

A file that is already formatted gives no edit and no message. A file whose Jinja is not complete
is not sent to `sqlfmt`; the Jinja error of the file is the message that matters.

## Verified when it was built

- `sqlfmt` reads the project's own configuration (`pyproject.toml`) when it gets the text on its
  standard input and is started in the folder of the file or above it.
- The real tool (0.30.0) on all 128 `.sql` files of the fixtures: 120 formatted, 5 already
  formatted, 1 refused by `sqlfmt` itself, 2 refused by the check (the `--@` case, and a space
  `sqlfmt` put between a `{%- endif %}` and the tag glued to it). Before rule 4 a third was
  refused for a comment that moved.
- The line numbers in the messages are right for the pair above.
