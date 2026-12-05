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
4. **Inside a Jinja tag:** white space, the kind of quote around a string (`'x'` and `"x"`), and
   a comma added before a closing bracket. `before.sql` lines 1 and 2 become `after.sql` lines
   1 to 9: the same call, other quotes, one more comma.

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

The message is one line. It starts the same way every time, says what would change at the first
place that differs, and ends by saying the file is unchanged. Line numbers are those of the text
on screen.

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

`sqlfmt` itself refuses the file (its first line of output follows the colon):

```
Not formatted: sqlfmt could not read this file: {its message}
```

`sqlfmt` was not found (after the colon: every place that was tried, in order):

```
Not formatted: dbt S2 formats with sqlfmt and found none (tried: sqlfmt on your PATH). Install it, or set dbtS2.format.sqlfmtPath.
```

`sqlfmt` did not finish:

```
Not formatted: sqlfmt did not answer within 10 seconds.
```

## Where the message shows

- **Format Document** (Shift+Alt+F), asked for by hand: a notification with the message.
- **Format on save:** no notification, the save goes through with the text as typed. The status
  bar entry shows a warning sign and its tooltip holds the message until the file is formatted
  or closed. Saving must never be held up or interrupted by formatting.
- The command line (`dbt-s2 format <file> --check`) prints the message after the file's path and
  exits 1.

A file that is already formatted gives no edit and no message. A file whose Jinja is not complete
is not sent to `sqlfmt`; the Jinja error of the file is the message that matters.

## To verify when this is built

- That `sqlfmt` reads the project's own configuration (`pyproject.toml`) when it gets the text on
  its standard input: dbt S2 starts it in the folder of the file.
- The time on a large model: the team's largest file took 440 ms in a measurement, and VS Code
  gives format on save 750 ms by default. If that is too tight in the devcontainer, the page
  "Moving from dbt Power User" gains a line for `editor.formatOnSaveTimeout`.
- That the line numbers in the messages are right for the pair above; they were counted by hand.
