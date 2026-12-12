use std::path::PathBuf;

use clap::parser::ValueSource;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

const ROOT_EXAMPLES: &str = "\
Examples:
  dbt-s2 trace --project . --model dim_customer --column customer_name
  dbt-s2 impact --project . --model hub_customer --column customer_key
  dbt-s2 corpus --project . --report coverage.json
  dbt-s2 lineage --project . --output lineage.json
  dbt-s2 compiled --project . dim_customer
  dbt-s2 trace --artifacts target --model dim_customer --column customer_name
  dbt-s2 ping --project .
  dbt-s2 sync --project . --report warehouse-columns.md
  dbt-s2 preview --project . order_payments --cte paid
  dbt-s2 diagnose --project . models/marts/dim_customer.sql
  dbt-s2 format --project . models/marts/dim_customer.sql --check
  dbt-s2 rename --project . hub_customer.hub_customer_hkey customer_hkey --dry-run
  dbt-s2 runs --project .
  dbt-s2 rules --project .

Where the project comes from:
  --project <dir>    compile the project offline, in-process, with the embedded dbt
                     engine; no database connection, hooks never run. Variables come
                     from your shell, then .env and .devcontainer/.env of the current
                     folder and of the project, then --env-file; a file's value wins
                     over the shell's, as in the editor, except for PATH and names
                     that start with LD_: only your shell sets those, and a file that
                     sets one is logged as a warning. A variable profiles.yml needs
                     without a default that is still unset gets an offline placeholder
                     (logged as a warning).
  --artifacts <dir>  read the output of `dbt compile` (manifest.json, compiled/).

Exit codes:
  0  success
  1  error (the message names the file, node, relation or variable), a check that
     found something, or the answer cannot be written (a reader that closed the
     pipe is told nothing)
  2  usage error (unknown flag or missing argument)
  3  cannot connect to SingleStore (ping, sync, preview, check, explain, profile,
     corpus --explain-previews)
  130  interrupted (Ctrl-C)";

const DIAGNOSE_HELP: &str = "\
Examples:
  dbt-s2 diagnose --project . models/marts/dim_customer.sql
  cat edited.sql | dbt-s2 diagnose --project . models/marts/dim_customer.sql --stdin
  dbt-s2 diagnose --project . --all --details diagnose-details.txt

Compiles the project offline and reads each file as the editor reads the text on
screen, without saving it. The checks the project turns off (`rules:` in dbt_s2.yml,
`dbtS2.rules` in .vscode/settings.json, see `dbt-s2 rules`; --settings names another
file, or `none`) are left out, as in the editor.

With files: one line per problem the editor would underline,
  <file>:<line>:<column>-<line>:<column> <severity> <code> <message>
lines and columns from 1, the end just past the problem, sorted; then a count line.
--stdin reads the text of the one file named from standard input instead of the disk.

With --all: every model, its text as saved, read as if it were typed, and compared
with what the editor shows for the saved file. Printed are counts and times only,
never a model name, path or SQL:
  models read, models equal, models that differ by kind: only typed (problems
  the saved file does not have), only saved (the reverse), other place (the same
  problems at other places), other text (anything else); how the texts were read;
  problems by code and severity, and the fixes offered; time per model (p50, p95,
  max) in total and per step, and the same for the ten largest templates.
Steps: jinja (dbt turning the Jinja into SQL), parse (the SQL parsed once more on its
own, part of trace), trace (the rest of tracing columns), lint, index (positions and
problems of the file).
--details writes the names: per model its result, times and differing problems.

Exit codes:
  0  no error among the problems (with --all: every model equal)
  1  an error among the problems (with --all: a model differs), or the project does
     not compile, or --stdin read nothing
  2  usage error";

const HOVER_HELP: &str = "\
Examples:
  dbt-s2 hover --project . models/marts/customer_orders.sql --at 44:5
  cat edited.sql | dbt-s2 hover --project . models/marts/dim_customer.sql --at 2:6 --stdin

Compiles the project offline and prints the card the editor shows when the mouse rests
at --at, as Markdown with its link targets: the same card as the hover and the panel
beside a completion item. --at is a line and a column, both from 1, the column in
characters. --stdin reads the text of the file from standard input instead of the disk,
as the text on screen.

A place without a card prints nothing. A problem the editor already shows at the place
has no card either: its sentence stands in the editor's hover, and `dbt-s2 diagnose`
lists it.

Exit codes:
  0  a card was printed
  1  no card at that place, or the project does not compile, or --stdin read nothing
  2  usage error";

const COMPLETE_HELP: &str = "\
Examples:
  dbt-s2 complete --project . models/marts/customer_orders.sql --at 20:18
  cat edited.sql | dbt-s2 complete --project . models/marts/dim_customer.sql --at 3:10 --stdin

Compiles the project offline and prints the list the editor shows when the key at --at
was just typed, before the text is analysed: one item per line,
  <label> | <what it is> | <what is inserted>
the last part left out when the label itself is inserted, `$1` and `$2` the places the
cursor visits; in the order the editor keeps. --at is a line and a column, both from 1,
the column in characters. --stdin reads the text of the file from standard input
instead of the disk, as the text on screen.

An empty list prints nothing, and the reason on standard error.

Exit codes:
  0  a list was printed
  1  the list is empty, or the project does not compile, or --stdin read nothing
  2  usage error";

const RENAME_HELP: &str = "\
Examples:
  dbt-s2 rename --project . hub_customer.hub_customer_hkey customer_hkey --dry-run
  dbt-s2 rename --project . raw.hub_customer.customer_bk customer_key
  dbt-s2 rename --project . models/marts/customer_orders.sql --at 1:6 hubs --dry-run

Renames a column of a model (<model>.<column>) or of a source (<source>.<table>.<column>)
everywhere it means that column, and nowhere else: in the SQL of every model that reads
it, in YAML keys and tests, through select * and into the arguments of Jinja calls. With
--at, renames what stands at that place of the file instead, as F2 in the editor does: a
CTE, a table alias, a column, a model inside ref( ), a macro. --at is a line and a
column, both from 1, the column in characters.

Before anything is written, every model the rename touches is rendered and traced again
with the edits; each must return what it returned before. A model or macro is renamed
by name and says so.

Prints the report: what is renamed, the counts, how it was proven, every edit with its
place, the places to change by hand and to look at, and what to do after the rename.
Without --dry-run the files are written too, and a renamed model's file is renamed.
When the rename cannot be made, nothing is written and the reason is printed on standard
error.

Exit codes:
  0  renamed (with --dry-run: the rename can be made)
  1  the rename cannot be made, or the project does not compile
  2  usage error";

const RUNS_HELP: &str = "\
Examples:
  dbt-s2 runs --project .

The last 20 runs of dbt the editor started for the project, newest first, as Show
Runs lists them: one line per run,
  <command> <model>   <outcome> · <time it ended, HH:MM>
the outcome from the 42nd column. The list is kept in the project's cache folder
(--cache-dir). No run yet prints nothing.

Exit codes:
  0  printed
  2  usage error";

const OUTCOME_HELP: &str = "\
Examples:
  dbt-s2 outcome --project . --target-path target --started 2026-12-06T14:01:50+01:00 --exit 1
  dbt-s2 outcome --project . --target-path target --started 2026-12-06T13:01:50Z --exit 130 \\
    --ended 2026-12-06T13:01:54Z

What the editor puts on each model after a run of dbt that has ended: reads
run_results.json and manifest.json in --target-path, and only a results file written
after --started. Prints one line per model the run included,
  <model>  <the lens beside Build>
then one line per problem,
  <file>:<line>:<column>-<line>:<column> <severity> <code> <message>
lines and columns from 1, then the message at the end of the run, if there is one.
--exit is dbt's exit code: 130 is a run that was stopped, 127 a dbt that was not
found. The time of day is the end's (--ended, default: when the results file was
written, else now), in this computer's time zone.

The place of a name SingleStore refused is found in the template through the
compiled SQL, so the project is compiled offline when a problem needs it.

Exit codes:
  0  printed
  1  the project does not compile
  2  usage error";

const FUNCTIONS_HELP: &str = "\
Examples:
  dbt-s2 functions
  dbt-s2 functions date_format

Without a name, one line per function SingleStore knows, from the measurements of its
engine:
  <name> | <what it is> | <how many arguments it takes> | <where it may be used>
With a name, the card the editor shows for it, as Markdown.

Exit codes:
  0  printed
  1  no function of that name
  2  usage error";

const SWEEP_HELP: &str = "\
Examples:
  dbt-s2 sweep --project . --positions 300
  dbt-s2 sweep --project . --positions 1000 --seed 7 --cache-dir /tmp/sweep-cache
  dbt-s2 sweep --project . --positions 300 --format json > sweep.json

Starts the language server inside this command, lets it read the project as the editor
does, and sends it every request the editor sends: hover, completion (and resolving one
item of the list), signature help, definition, references, highlights, document and
workspace symbols, code lens, code actions, inlay hints, document links, semantic
tokens, folding and selection ranges, prepare rename, and call hierarchy. It asks at
--positions places spread over the .sql and .yml files of the project (models, macros,
tests, snapshots, analyses, YAML, other .sql), every kind getting some, and opens each
file once to count the problems the server publishes for it. The same --seed picks the
same places. Files under target/, dbt_packages/, logs/ and hidden folders are left out.
Formatting, the rename itself and everything that needs a warehouse are not sent; the
project is not written to and no database is used.

The table has a row per kind of request: how many were sent, and how each ended:
answered (with something in it), empty (null or an empty list), refused (the server's
plain no, with a sentence for the user, as for a place with no name to rename), errors
(any other error response), panics (one was caught meanwhile) and timeouts (no answer
within 60 seconds), then the time of those that came back, in milliseconds: p50 (the
median), p95 (the 95th percentile) and max. Above it: the time to read the project,
the models and columns it has, and the peak memory after reading and at the end. Below
it: the time from a one-character edit of the largest model to its fresh diagnostics
(median of 5). The diagnostics row counts SQL files opened, not places; its times, like
the edit's, include the pause the server keeps for more typing before it reads a text.
After the table each panic is listed with the request, where in the source code (file,
line, column) it happened, and what kind of place it was asked at: the kind of file,
whether the place is plain code, a comment, a string or a Jinja tag, and whether its
line holds non-ASCII text.

It prints numbers and fixed words only, and the source location of a panic, on standard
output and on standard error: never a file, model or column name, any text of the
project, or what a panic said. --format json prints the same numbers as one JSON
object.

Environment:
  DBT_S2_PROJECT, DBT_S2_PROFILES_DIR, DBT_S2_TARGET, DBT_S2_VARS, DBT_S2_CACHE_DIR,
  DBT_S2_ENV_FILE, and the variables profiles.yml reads (for example
  SINGLESTORE_HOST, SINGLESTORE_PASS), from your shell, then .env and
  .devcontainer/.env of the current folder and of the project, then --env-file; a
  file's value wins over the shell's, except for PATH and names that start with LD_:
  only your shell sets those.

Exit codes:
  0  swept, and no request ended in an error, a panic or without an answer
  1  a request did, or the server stopped early, or the project does not load
  2  usage error";

const FORMAT_HELP: &str = "\
Examples:
  dbt-s2 format --project . models/marts/dim_customer.sql
  dbt-s2 format --project . models/marts/*.sql --check
  dbt-s2 format --project . models/marts/dim_customer.sql --diff
  dbt-s2 format --project . models/marts/dim_customer.sql --sqlfmt ~/.local/bin/sqlfmt \\
    --sqlfmt-arg=--line-length --sqlfmt-arg=100

Hands each file to sqlfmt (started in the project folder, so it
reads the project's pyproject.toml) and writes its result only when it differs from
the file in layout alone: white space, line breaks, the case of SQL words, wrapped
comments. A result that changes anything else is never written. The editor's Format
Document does the same.

One line per file:
  formatted <file>
  unchanged <file>
  <file>: Not formatted: <why>
--check writes nothing; --diff writes nothing and prints a unified diff of what
would change (the lines above then go to standard error). A file that is not SQL is
unchanged.

Exit codes:
  0  every file was formatted or already was (with --check: none would change)
  1  a file could not be formatted, or (with --check) would change
  2  usage error";

const LINT_HELP: &str = "\
Examples:
  dbt-s2 lint --project .
  dbt-s2 lint --project . customer_orders dim_customer --skip shard-key
  dbt-s2 lint --project . --only chunk-join --fail-on warning --format json
  dbt-s2 lint --explain chunk-join

Compiles the project offline, traces every model and checks it. A finding sits on the
file the user edits: the model's template, or the YAML file that holds the setting or
the column; a finding inside the SQL a macro call renders sits on the call, or on the
argument of the call that names the table it is about. Under a finding: the places it
refers to. Load errors of the project come first.

Rules:
chunk-join       warning  a join between two chunk-filtered inputs that does not match their filter columns
chunk-repeat     warning  rows that every chunk of a rebuild returns again
chunk-group      warning  a GROUP BY, DISTINCT or aggregate that leaves out the chunk key
chunk-window     warning  a window that is not partitioned by the chunk key
chunk-limit      warning  a LIMIT in a chunked rebuild
chunk-no-key     error    chunks with nothing to split on
chunk-output     warning  chunks that split the result instead of the inputs
key-column       error    a key setting that names a column the model does not return
table-keys       error    key settings that SingleStore refuses together
shard-key        hint     a shard key that the joins on the table do not use
yaml-column      warning  a column the YAML lists and the SQL does not return
contract-column  error    an enforced contract whose columns differ from the SQL
select-star      hint     a star over a table whose columns are not known

dbt-s2 lint --explain <rule> says why a rule matters, what to do, and when it is
wrong. To accept a finding on a model, allow its rule in the model's YAML:
  config:
    meta: {dbt_s2: {allow: [chunk-group]}}
The summary counts the findings a model allows.

Which rules are on: a rule takes its state from the most specific place that names it:
built in, then `rules:` in dbt_s2.yml next to dbt_project.yml (its problems are
printed first and do not stop the run), then `dbtS2.rules` in .vscode/settings.json
(--settings names another file, or `none`), then --skip and --only. The first line says
which places were read, `Rules: built in, dbt_s2.yml`; with --format json they are
`rules_from`. `dbt-s2 rules` lists every rule with its state and its place.

Exit codes:
  0  nothing at or above --fail-on (default: error)
  1  a finding at or above --fail-on, a load error of the project, a settings file
     that cannot be read (the message names the file and the line), or the project
     does not compile
  2  usage error (an unknown rule names the rules)";

const STYLE_HELP: &str = "\
Examples:
  dbt-s2 style --project .
  dbt-s2 style --project . customer_orders dim_customer
  dbt-s2 style --project . --check
  dbt-s2 style --project . --format json > style.json
  dbt-s2 style --project . --out ../refactored

Compiles the project offline, then reads each model as dbt S2: Refactor File does in the
editor, and prints what it would do: the places it would change per rule, the places it
would leave as they were and why, and the places that are yours to decide. Every change
is proven first, as in the editor. No connection is made, and nothing is written but
what --out asks for. The rules are the editor's, except the user's own settings: `extends:`,
`rules:` and `style:` in dbt_s2.yml next to dbt_project.yml (its problems are printed first
and do not stop the run), the settings of .vscode/settings.json that name rules and values
(`dbtS2.rules` and every `dbtS2.style.*`; --settings names another file, or `none`; the more
specific place wins, and `dbt-s2 rules` says which named what), and a model's
`meta: {dbt_s2: {allow: [...]}}` hold here too. That includes the rules the project defines
(`style.custom_rules`, `function_renames`, `type_renames`), which are proven as the built-in
ones are. The first line says which places were read: `Rules: built in, dbt_s2.yml`. How the warehouse converts values is read from the
columns kept by dbt-s2 sync or the editor (--warehouse-columns kept); without them a cast to
a date or a time is left to you.

Text: one line per model that has something, with a line below it for the places
changed per rule (a second line, `project`, for those the project's own rules changed),
one for each place left (with its reason) and one for each place to
decide; then the totals: models per outcome, places per rule (the project's own rules
apart, under `By project-defined rules`), places left per kind of reason, places to decide,
and the time. A model with nothing to say is not listed. The
line of a place left or to decide is a line of the model after its changes (the text
--out writes), not of the file on disk; a line under the totals says so whenever a model
that changes lists such a place.

--format json prints one object:
  rules_from     the places read, as the first line of the text says them
  problems       the problems of dbt_s2.yml, of the files it extends and of the settings:
                 place, file, line, column, message (the same in dbt-s2 rules and lint)
  load_problems  files of the project that did not load, the same way
  write_failures the models --out did not write: path, reason (an empty list without
                 --out)
  models         per model: path, outcome (changed, nothing, nothing_proven,
                 does_not_compile, failed), changed (places per rule),
                 changed_by_project_rules (those of changed that the project's own
                 rules made), left (rule, line, class, reason), decide (rule, line,
                 what), reason (why nothing was made of the model, else null), ms
  totals         models (per outcome), places (per rule), places_by_project_rules
                 (those of places that the project's own rules made), left (per kind
                 of reason:
                 jinja_block, macro_call, not_in_file, proof_failed, rule_refuses),
                 decide (per rule), load_problems, load_ms, ms
  The line of a place in left and decide is a line of the model after its changes (the
  text --out writes), not of the file on disk.

--out <dir> writes, for each model that changes, the text Refactor File would leave to
<dir>/<the model's path in the project>, and nothing else. The folder must lie outside
the project, also through `..` or a link (inside it, the models written there would be
read as the project's own); it is made when missing. A model whose path leaves the
project's folders is not written, and a line says so. Without --out nothing is written.
Each file is written whole or not at all (a temporary file in its folder, then a rename).
The text is the one each model was proven on, not the file as it is when it is written. A
model that cannot be written is told on the error output, with the reason, and listed in
write_failures of the JSON; the other models are still written, the report is printed as
always, and the exit code is 1.

--threads reads that many models at once. The engine that turns Jinja into SQL takes
one model at a time, so more threads help with the rest: finding and proving. A crash
while reading one model is that model's outcome, failed; the others are still read.

Exit codes:
  0  every model was read; with --check, none would change
  1  with --check, a model would change; or a model failed, a file of the project did
     not load, a settings file cannot be read (the message names the file and the
     line), the project does not compile, or --out could not write a model
  2  usage error, or --out names a folder inside the project, or one dbt S2 cannot
     follow";

const RULES_HELP: &str = "\
Examples:
  dbt-s2 rules --project .
  dbt-s2 rules --project . --format json
  dbt-s2 rules --project . --settings none

Prints what is in force for a project: every check and style rule with its state (on,
off, or fix for a rule to decide that has one fix) and the place that named it, what a
less specific place said instead, the values of the house style with their places, and
the problems of dbt_s2.yml and of the settings. The project need not compile; nothing
is connected and nothing is written.

A rule takes its state from the most specific place that names it, and so does each
value, whole: built in, then `extends:`, `rules:` and `style:` in dbt_s2.yml (or
dbt_s2.yaml, dbt-s2.yml, dbt-s2.yaml: the first that is there), then the settings of
.vscode/settings.json in the project, else in the first folder above it, up to the
one that holds .git (--settings <file> names another file, `none` reads none). The
settings are dbtS2.rules, every dbtS2.style.* (dbtS2.style.extends and
dbtS2.style.customRules among them) and the deprecated dbtS2.lint.disabledRules; nothing
else is taken from the file, and each is read as the editor reads it. A pack that
`extends` names is a preset (singlestore, dbt-labs, ansi-sql, minimal) or a YAML file
inside the repository; what the file itself names wins over it. Your user settings in
VS Code are not read here, so the editor can differ from this by them alone.

The first line says which places were read, `Rules: built in, dbt_s2.yml`. With
--format json one object: rules_from, rules (rule, group, state, named_by, others),
values (value, in_force, named_by, others), extends (scope, entry, kind: preset or
file), custom_rules (rule, state, named_by, defined_in, others, mode, summary, match,
replace, where, because) and problems (place, file, line, column, message); `others` are
the less specific places that said something else, `line` is the line in dbt_s2.yml,
else null. In custom_rules, named_by is the place that said the rule's state (on, off),
and defined_in the place of the value of `style:` that defines the rule: they differ when
the workspace's settings turn off a rule the project file writes. A problem of a file
that `extends:` names has the place `extended_file` and that file by its number as its
file, `extended file 1, line 4`, with no line.
A value that is a setting of the expanded house style (not_equal, alias_as, sql_case,
and the rest) has in_force as the line that the text shows. custom_rules lists the
rules the project defines, `function_renames` and `type_renames` lowered to rules
included, under the id the text shows; `rules:` names them like any other rule.

Exit codes:
  0  printed
  1  a settings file that cannot be read (the message names the file and the line)
  2  usage error";

const CHUNKS_HELP: &str = "\
Examples:
  dbt-s2 chunks --project . customer_orders
  dbt-s2 chunks --project . order_amounts --format json

Compiles the project offline and shows how a model with `chunks` is rebuilt: every
relation its first build reads, with the column of the chunk filter each chunk reads
its part by, or \"all of it\" for an input read in full; then what the chunk checks of
dbt-s2 lint examined and what they could not follow. Without chunk filters, which
column splits the result.

Exit codes:
  0  the plan was printed (also for a model that is not rebuilt in chunks)
  1  the model is not in the project, or the project does not compile
  2  usage error";

const EXPLAIN_HELP: &str = "\
Examples:
  dbt-s2 explain --project . customer_orders
  dbt-s2 explain --project . order_payments --cte paid
  dbt-s2 explain --project . customer_orders --output json > plan.json

Sends `EXPLAIN JSON` of the statement a preview would send (missing upstream models
read from --fallback-target or computed on the fly, as a preview does) and prints the
plan as a tree: each step with what it works on and its estimated rows. A Repartition
or Broadcast step, which moves rows between leaves, has one sentence below it saying
why that costs. Nothing is run.

Exit codes:
  0  the plan was printed (or, with --print-sql, the statements were)
  1  not sent (the guard refused it, or a table it reads is missing), rejected by
     SingleStore, or cannot go live
  2  usage error
  3  cannot connect: host unreachable, login refused, encryption failed";

const PROFILE_HELP: &str = "\
Examples:
  dbt-s2 profile --project . customer_orders
  dbt-s2 profile --project . customer_orders --yes --timeout 120

Runs the whole statement a preview would send, as `PROFILE`, counts and drops its
rows, then reads `SHOW PROFILE JSON` on the same session and prints the plan with the
rows and milliseconds of each step. It asks first: without --yes it prints the question
with the plan's estimate of the rows read (an EXPLAIN is sent for it) and runs nothing.
--timeout stops the statement on the warehouse.

Exit codes:
  0  the profile was printed (or, with --print-sql, the statements were)
  1  not confirmed with --yes, not sent, rejected, or stopped by the time limit
  2  usage error
  3  cannot connect: host unreachable, login refused, encryption failed";

const CHECK_HELP: &str = "\
Examples:
  dbt-s2 check --project . order_payments
  dbt-s2 check --project . --all
  dbt-s2 check --project . --all --fallback-target run

Asks SingleStore for the result shape of each model's compiled SQL, without rows:
the statement a preview of the whole model sends, with missing upstream models read
from --fallback-target or computed on the fly, as a preview does. One line per model:

  <model> · clean · <n> columns
  <model> · rejected, then <file>:<line>:<column>: SingleStore's message and number
  <model> · differs, then the columns lineage traced and SingleStore returns
  <model> · not sent, then why (a missing source, more than 20 missing models)

A rejection is placed on the template as the editor places it: an unknown column
(1054) on its reference, a missing table (1146) on its ref() or source() call, a
syntax error (1064) on the line of the text after `near`. Statements sent are
appended to <cache dir>/live/statements.sql.

Exit codes:
  0  every model checked is clean (or, with --print-sql, the statements were printed)
  1  a model was rejected, differs from lineage, or was not sent; or cannot go live
  2  usage error
  3  cannot connect: host unreachable, login refused, encryption failed";

const RELATIONS_HELP: &str = "\
Examples:
  dbt-s2 relations --project . --target run
  dbt-s2 relations --project . --target run --output json

Resolves the project under the target the way dbt does (profiles, configs, aliases)
without rendering any model, and prints where each model, seed and snapshot is built.
Opens no connection. Unless --cache-dir is given, the engine works in a folder of its
own, <cache dir>/relations/<target>, so it never disturbs the editor's.

The editor reads this list for dbtS2.live.fallbackTarget: a model whose table is
missing on the active target is then read from its table under that target.
";

const PREVIEW_HELP: &str = "\
Examples:
  dbt-s2 preview --project . order_payments
  dbt-s2 preview --project . order_payments --cte paid --limit 50
  dbt-s2 preview --project . orders_incremental --variant full-refresh
  dbt-s2 preview --project . order_payments --output csv > rows.csv
  dbt-s2 preview --project . order_payments --print-sql

Compiles the project offline, then sends one read-only SELECT: the model's compiled
SQL as written, or the part of it up to one CTE of its main query followed by
`select * from <cte>`. A row limit is appended (one row more than shown, so the
header can say whether more exist); a statement with a LIMIT of its own is sent as
written, and a UNION is wrapped in `select * from (...) limit N`. Before that, a read
of information_schema.tables checks that every table it reads exists. An upstream
model that is not built on the target is read from its table under --fallback-target
when that exists, else computed on the fly: its compiled SQL (full refresh) becomes a
CTE `__s2__<model>`, at most --inline-limit models. The header counts both. A missing
source, or more missing models than that, stops the preview with the dbt command that
builds them. Nothing else is sent; the project is never run.

--variant auto previews an incremental model as its incremental run when its own
table exists, else as the full refresh.

The first line printed is the header: scope, model, target, variant, rows and time.
--output table aligns the rows (numbers right-aligned, NULL for null, long text
shortened); csv writes every value whole; json writes the result page the editor
shows. Statements sent are appended to <cache dir>/live/statements.sql.

Environment:
  DBT_S2_PROJECT, DBT_S2_PROFILES_DIR, DBT_S2_TARGET, DBT_S2_VARS, DBT_S2_CACHE_DIR,
  DBT_S2_DRIVER, DBT_S2_PRINT_SQL, DBT_S2_ROW_LIMIT, DBT_S2_TIMEOUT_SECONDS,
  DBT_S2_FALLBACK_TARGET, DBT_S2_INLINE_LIMIT, DBT_S2_ENV_FILE, and the variables profiles.yml reads (for example
  SINGLESTORE_HOST, SINGLESTORE_PASS), from your shell, then .env and
  .devcontainer/.env of the current folder and of the project, then --env-file; a
  file's value wins over the shell's, except for PATH and names that start with
  LD_: only your shell sets those, and a file that sets one is logged as a warning.

Exit codes:
  0  the rows were read (or, with --print-sql, the statements were printed)
  1  not sent (the read-only guard refused it, or a table it reads is missing),
     rejected by SingleStore, stopped by the time limit, or cannot go live
  2  usage error
  3  cannot connect: host unreachable, login refused, encryption failed";

const PING_HELP: &str = "\
Examples:
  dbt-s2 ping --project .
  dbt-s2 ping --project . --target run --verbose
  dbt-s2 ping --project . --print-sql
  DBT_S2_DRIVER=/path/to/libadbc_driver_singlestore.so dbt-s2 ping --project .

Connects to SingleStore with the target's resolved profile, the way dbt does, and
sends two read-only statements: who am I, which version, which sql_mode; then a fixed
SELECT that checks the server reads comments and strings as dbt S2 does (sent on every
new session; any other answer keeps dbt S2 offline). Credentials
come from the profile and its environment variables; nothing is stored, and the
password is never shown. Statements sent are appended to
<cache dir>/live/statements.sql.

--verbose adds what helps when the first contact fails: the profile's key names (never
their values), the connection string without user and password, the ssl_mode asked
for and the tls= value it became, the session's connection and aggregator ids and time
zone, every driver path tried, and the driver file's size and sha256.

The driver (libadbc_driver_singlestore.so) is searched in this order, absolute paths
only: --driver (DBT_S2_DRIVER), <folder of dbt-s2>/../lib/dbt/. It is loaded once
per process.

Environment:
  DBT_S2_PROJECT, DBT_S2_PROFILES_DIR, DBT_S2_TARGET, DBT_S2_VARS, DBT_S2_CACHE_DIR,
  DBT_S2_DRIVER, DBT_S2_PRINT_SQL, DBT_S2_VERBOSE, DBT_S2_ENV_FILE, and the
  variables profiles.yml reads (for example SINGLESTORE_HOST, SINGLESTORE_PASS).
  Those are read from your shell, then from .env and .devcontainer/.env of the
  current folder and of the project, then from --env-file, as the editor reads
  them; a file's value wins over the shell's, except for PATH and names that start
  with LD_: only your shell sets those, and a file that sets one is logged as a
  warning. --verbose says where each came from.

Exit codes:
  0  connected (or, with --print-sql, the statements were printed)
  1  cannot go live: a variable is missing, the target is not SingleStore, the
     driver is missing, a profile value is unsafe, or the session's sql_mode
     changes how text values end
  2  usage error
  3  cannot connect: host unreachable, login refused, encryption failed";

const SYNC_HELP: &str = "\
Examples:
  dbt-s2 sync --project .
  dbt-s2 sync --project . --report warehouse-columns.md
  dbt-s2 preview --project . order_payments --cte paid
  dbt-s2 sync --project . --print-sql

Compiles the project offline, then reads the columns of every source table, and of
every table a macro asked about while compiling, from information_schema.columns of
the target's warehouse. Nothing else is sent; the project is never run. Credentials
come from the profile and its environment variables, as for dbt-s2 ping.

The columns are kept in <cache dir>/warehouse/, one file per host, port, user and
database, readable by you only; the language server uses them, also offline.
Statements sent are appended to <cache dir>/live/statements.sql.

The report (Markdown, on stdout or in --report) lists the tables not found, the
columns YAML declares that the warehouse lacks, the warehouse columns YAML does not
declare (those models read first), and YAML to copy.

Environment:
  DBT_S2_PROJECT, DBT_S2_PROFILES_DIR, DBT_S2_TARGET, DBT_S2_VARS, DBT_S2_CACHE_DIR,
  DBT_S2_DRIVER, DBT_S2_PRINT_SQL, DBT_S2_REPORT, DBT_S2_ENV_FILE, and the variables
  profiles.yml reads (for example SINGLESTORE_HOST, SINGLESTORE_PASS), from your
  shell, then .env and .devcontainer/.env of the current folder and of the project,
  then --env-file; a file's value wins over the shell's, except for PATH and names
  that start with LD_: only your shell sets those, and a file that sets one is
  logged as a warning.

Exit codes:
  0  the columns were read (or, with --print-sql, the statements were printed)
  1  cannot go live (a variable is missing, the target is not SingleStore, the
     driver is missing, a profile value is unsafe), or the project does not compile
  2  usage error
  3  cannot connect: host unreachable, login refused, encryption failed";

#[derive(Debug, Parser)]
#[command(
    name = "dbt-s2",
    version,
    about = "Column lineage for dbt v2 projects on SingleStore.",
    long_about = "Column lineage for dbt v2 projects on SingleStore.\n\n\
        Runs as the language server behind the dbt S2 VS Code extension, and as a \
        command-line tool that traces columns through a project's compiled SQL.",
    after_long_help = ROOT_EXAMPLES
)]
pub struct Cli {
    /// dbt project root for --artifacts: adds source maps and seed CSV headers
    #[arg(long, env = "DBT_S2_PROJECT_DIR", global = true, default_value = ".")]
    pub project_dir: PathBuf,

    /// Output as human-readable text or as JSON; only trace, impact, corpus, lint,
    /// chunks, style, rules and sweep write JSON. With --format json, standard output is
    /// one JSON object when the command has a report, and empty when it has none; the
    /// reason is on standard error, with exit code 1 or 2
    #[arg(long, env = "DBT_S2_FORMAT", global = true, default_value = "text")]
    pub format: OutputFormat,

    /// Also write every log event as one JSON object per line to this file
    #[arg(long, env = "DBT_S2_LOG_FILE", global = true)]
    pub log_file: Option<PathBuf>,

    /// Log debug events too (stderr and the log file)
    #[arg(long, env = "DBT_S2_VERBOSE", global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the language server (the VS Code extension starts this)
    #[command(
        after_long_help = "Examples:\n  dbt-s2 lsp --pipe /tmp/dbt-s2.sock\n\n\
        The project and its settings come from the client's initializationOptions \
        (projectDir, profilesDir, target, vars, cacheDir, sourceColumns, debounceMs). \
        Never stdio: the embedded dbt engine may print to stdout."
    )]
    Lsp(LspArgs),

    /// Export the column lineage of the whole project as JSON
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 lineage --project . --output lineage.json\n  \
        dbt-s2 lineage --artifacts target > lineage.json\n\n\
        The file holds every node (layer, colour, materialization, columns with \
        their coverage), every column edge (role, transform, confidence, render \
        variants) and every row dependency (filter, join key, grouping, sort).")]
    Lineage(LineageArgs),

    /// Trace a column upstream to its sources or downstream to its uses
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 trace --project . --model dim_customer --column customer_name\n  \
        dbt-s2 trace --artifacts target --model hub_customer --column customer_key \
        --direction down --depth 2")]
    Trace(TraceArgs),

    /// List everything a change to these columns affects downstream, by database
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 impact --project . --model hub_customer --column customer_key\n  \
        dbt-s2 impact --artifacts target --model sat_customer --column name \
        --column email --format json\n\n\
        Value flow: columns whose values are computed from the changed columns.\n\
        Row use: models whose rows depend on them through a filter, join, grouping \
        or sort.")]
    Impact(ImpactArgs),

    /// Trace every model of a project and report coverage
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 corpus --project . --report coverage.json\n  \
        dbt-s2 corpus --artifacts target --project-dir . --report coverage.json\n\n\
        The summary goes to stdout; --report writes every node, untraced column \
        and lineage issue as JSON.\n\
        \"Documented columns inferred\" is the share of models whose YAML columns \
        all appear in the inferred output.\n\n\
        --actual-columns checks the inferred names and order of every model and seed \
        against the relations the database created. Make the dump with:\n  \
        singlestore --batch -e \"select table_schema, table_name, column_name, \
        ordinal_position from information_schema.columns \
        where table_schema = '<database>'\" > columns.tsv\n  \
        dbt-s2 corpus --project . --actual-columns columns.tsv\n\n\
        --shadow-ddl <dir> writes the DDL of an empty copy of the project's tables for \
        server/scripts/shadow.sh, and --explain-previews asks SingleStore to EXPLAIN \
        every preview statement (exit 1 when it rejects one, 3 when it cannot \
        connect). Both print counts only.")]
    Corpus(CorpusArgs),

    /// Connect to SingleStore with the project's profile and report what answered
    #[command(after_long_help = PING_HELP)]
    Ping(PingArgs),

    /// Read the columns of the project's sources from SingleStore and report what YAML
    /// misses
    #[command(after_long_help = SYNC_HELP)]
    Sync(SyncArgs),

    /// Show the first rows of a model, or of one CTE of it, from SingleStore
    #[command(after_long_help = PREVIEW_HELP)]
    Preview(PreviewArgs),

    /// SingleStore's plan of a model or CTE, as a tree with flagged steps
    #[command(after_long_help = EXPLAIN_HELP)]
    Explain(ExplainArgs),

    /// Run a model or CTE whole, its rows dropped, and show what each step did
    #[command(after_long_help = PROFILE_HELP)]
    Profile(ProfileArgs),

    /// Ask SingleStore whether it accepts a model's SQL, and with which columns
    #[command(after_long_help = CHECK_HELP)]
    Check(CheckArgs),

    /// Where each model lives under a target; resolves the project, renders nothing
    #[command(after_long_help = RELATIONS_HELP)]
    Relations(RelationsArgs),

    /// Check chunked rebuilds, key settings and YAML columns of a project's models
    #[command(
        after_long_help = LINT_HELP,
        mut_group("source", |group| group.required(false))
    )]
    Lint(LintArgs),

    /// Show what each chunk of a model's chunked rebuild reads
    #[command(after_long_help = CHUNKS_HELP)]
    Chunks(ChunksArgs),

    /// What Refactor File would change in each model, and what it leaves to you
    #[command(after_long_help = STYLE_HELP)]
    Style(StyleArgs),

    /// Every check and style rule of a project with its state and the place that named it
    #[command(after_long_help = RULES_HELP)]
    Rules(RulesArgs),

    /// What the editor would underline for a file, without saving it
    #[command(after_long_help = DIAGNOSE_HELP)]
    Diagnose(DiagnoseArgs),

    /// The card the editor shows under the mouse at a place of a file
    #[command(after_long_help = HOVER_HELP)]
    Hover(HoverArgs),

    /// The list the editor offers at a place of a file
    #[command(after_long_help = COMPLETE_HELP)]
    Complete(HoverArgs),

    /// Rename a column, CTE, alias, model or macro where it means that thing
    #[command(after_long_help = RENAME_HELP)]
    Rename(RenameArgs),

    /// The functions of SingleStore, or the card of one
    #[command(after_long_help = FUNCTIONS_HELP)]
    Functions(FunctionsArgs),

    /// The last runs of dbt the editor started for a project
    #[command(after_long_help = RUNS_HELP)]
    Runs(RunsArgs),

    /// What the editor puts on each model after a run of dbt
    #[command(after_long_help = OUTCOME_HELP)]
    Outcome(OutcomeArgs),

    /// Send the language server every request of the editor at places spread over a
    /// project, and count the answers and their times
    #[command(after_long_help = SWEEP_HELP)]
    Sweep(SweepArgs),

    /// Format SQL files with sqlfmt, changing nothing but the layout
    #[command(after_long_help = FORMAT_HELP)]
    Format(FormatArgs),

    /// Print the compiled SQL of one model
    #[command(after_long_help = "Examples:\n  \
        dbt-s2 compiled --project . dim_customer\n  \
        dbt-s2 compiled --project . fct_orders --variant full-refresh")]
    Compiled(CompiledArgs),
}

#[derive(Debug, Args)]
pub struct LspArgs {
    /// Unix socket the client listens on; the server connects to it and speaks LSP
    #[arg(long, env = "DBT_S2_PIPE")]
    pub pipe: PathBuf,
}

/// Where the project comes from.
#[derive(Debug, Args)]
#[group(id = "source", required = true, multiple = false)]
pub struct SourceArgs {
    /// dbt project to compile offline with the embedded engine (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", group = "source")]
    pub project: Option<PathBuf>,

    /// dbt target directory with manifest.json and compiled/ (from dbt compile);
    /// --project-dir adds source maps and seed CSV headers
    #[arg(long, env = "DBT_S2_ARTIFACTS", group = "source")]
    pub artifacts: Option<PathBuf>,

    /// Whether the columns a source declares in YAML are all it has
    #[arg(long, env = "DBT_S2_SOURCE_COLUMNS", default_value = "auto")]
    pub source_columns: SourceColumnsArg,

    #[command(flatten)]
    pub engine: EngineArgs,
}

/// How the embedded engine compiles a --project.
#[derive(Debug, Clone, Args)]
pub struct EngineArgs {
    /// Folder with profiles.yml for --project (default: the project folder)
    #[arg(long, env = "DBT_S2_PROFILES_DIR")]
    pub profiles_dir: Option<PathBuf>,

    /// Target in profiles.yml for --project (default: the profile's own)
    #[arg(long, env = "DBT_S2_TARGET")]
    pub target: Option<String>,

    /// Project variables for --project, as YAML, like dbt --vars
    #[arg(long, env = "DBT_S2_VARS")]
    pub vars: Option<String>,

    /// Where the engine writes compiled SQL and logs
    /// (default: ~/.cache/dbt-s2/projects/<project>-<hash>)
    #[arg(long, env = "DBT_S2_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,

    /// Whether the engine may install missing packages (network; writes dbt_packages/
    /// and package-lock.yml in the project)
    #[arg(long, env = "DBT_S2_INSTALL_PACKAGES", default_value = "never")]
    pub install_packages: InstallPackagesArg,

    /// One more file of variables, read after .env and .devcontainer/.env of the
    /// current folder and of the project (the editor's dbtS2.envFile)
    #[arg(long, env = "DBT_S2_ENV_FILE")]
    pub env_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum InstallPackagesArg {
    /// Stop with a message naming the missing packages
    Never,
    /// Install them, as `dbt deps` would
    WhenMissing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SourceColumnsArg {
    /// Complete until a model reads a column the YAML does not list; that source is
    /// then partial, and the corpus report lists the columns its YAML is missing
    Auto,
    /// The declared columns are all the table has
    Complete,
    /// The table may have more columns than declared
    Partial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum WarehouseColumnsArg {
    /// Use them when a kept file matches the profile's host, port, user and database
    Kept,
    /// YAML only
    Ignore,
}

#[derive(Debug, Args)]
pub struct LineageArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Write the JSON to this file instead of stdout
    #[arg(long, env = "DBT_S2_OUTPUT")]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Direction {
    #[value(alias = "up")]
    Upstream,
    #[value(alias = "down")]
    Downstream,
}

#[derive(Debug, Args)]
pub struct TraceArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Model to start from: its name or unique id
    #[arg(long, env = "DBT_S2_MODEL")]
    pub model: String,

    /// Column of that model to start from
    #[arg(long)]
    pub column: String,

    /// Follow the column towards its sources (up) or towards its uses (down)
    #[arg(long, env = "DBT_S2_DIRECTION", default_value = "upstream")]
    pub direction: Direction,

    /// How many models to cross: a number, or "all"
    #[arg(long, env = "DBT_S2_DEPTH", default_value = "all")]
    pub depth: String,
}

#[derive(Debug, Args)]
pub struct ImpactArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Model whose columns change: its name or unique id
    #[arg(long, env = "DBT_S2_MODEL")]
    pub model: String,

    /// Column that changes; repeat for several
    #[arg(long = "column", required = true)]
    pub columns: Vec<String>,
}

#[derive(Debug, Args)]
pub struct CorpusArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Also run every compiled model through live mode's read-only guard and count
    /// the results per reason, and resolve every model and main-query CTE as a
    /// preview without a connection (details in --report)
    #[arg(long, env = "DBT_S2_GUARD")]
    pub guard: bool,

    /// Write the full detail as JSON to this file
    #[arg(long, env = "DBT_S2_REPORT")]
    pub report: Option<PathBuf>,

    /// Compare the inferred output columns with this dump of
    /// information_schema.columns (tab-separated, with a header); exit 1 if any differ
    #[arg(long, env = "DBT_S2_ACTUAL_COLUMNS")]
    pub actual_columns: Option<PathBuf>,

    /// Write the DDL of an empty copy of the project's tables into this folder
    /// (databases.txt, sources.sql, models.sql) for server/scripts/shadow.sh; --project
    /// only. Prints counts only, never a name of the project
    #[arg(long, env = "DBT_S2_SHADOW_DDL", conflicts_with = "artifacts")]
    pub shadow_ddl: Option<PathBuf>,

    /// Go live and send EXPLAIN of the preview statement of every model and every CTE
    /// of its main query (no rows are read); --project only. Prints counts only;
    /// --report holds one entry per statement, readable by you only
    #[arg(long, env = "DBT_S2_EXPLAIN_PREVIEWS", conflicts_with = "artifacts")]
    pub explain_previews: bool,

    /// The SingleStore driver file (libadbc_driver_singlestore.so), an absolute path,
    /// for --explain-previews; searched before the bundled location
    #[arg(long, env = "DBT_S2_DRIVER")]
    pub driver: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VariantArg {
    /// As a normal run renders it (`is_incremental()` true for incremental models)
    Normal,
    /// As `--full-refresh` renders it (incremental models only)
    FullRefresh,
}

#[derive(Debug, Args)]
pub struct CompiledArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Model name or unique id, e.g. dim_customer
    pub model: String,

    /// Which render of an incremental model
    #[arg(long, env = "DBT_S2_VARIANT", default_value = "normal")]
    pub variant: VariantArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FailOnArg {
    /// Exit 1 on an error
    Error,
    /// Exit 1 on an error or a warning
    Warning,
    /// Exit 1 on any finding
    Hint,
    /// Always exit 0 once the project is checked
    Never,
}

/// A rule by its name; an unknown name lists the rules.
fn parse_rule(name: &str) -> Result<s2_lint::Rule, String> {
    s2_lint::Rule::parse(name).ok_or_else(|| {
        let known: Vec<&str> =
            s2_lint::Rule::ALL.iter().map(|rule| rule.id()).collect();
        format!("unknown rule {name:?}; the rules are: {}", known.join(", "))
    })
}

#[derive(Debug, Args)]
pub struct LintArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Models to report on, by name or unique id (default: every model)
    pub models: Vec<String>,

    /// Leave out a rule; repeat for several
    #[arg(long = "skip", value_parser = parse_rule)]
    pub skip: Vec<s2_lint::Rule>,

    /// Check only this rule; repeat for several
    #[arg(long = "only", value_parser = parse_rule)]
    pub only: Vec<s2_lint::Rule>,

    #[command(flatten)]
    pub settings: SettingsArgs,

    /// The least severe finding that makes the exit code 1
    #[arg(long, env = "DBT_S2_FAIL_ON", default_value = "error")]
    pub fail_on: FailOnArg,

    /// Print what a rule checks, why it matters and what to do; needs no project, and
    /// the other options are not used
    #[arg(long, value_parser = parse_rule)]
    pub explain: Option<s2_lint::Rule>,
}

#[derive(Debug, Args)]
pub struct ChunksArgs {
    #[command(flatten)]
    pub source: SourceArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor); --project only
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Model name or unique id, e.g. customer_orders
    pub model: String,
}

#[derive(Debug, Args)]
pub struct StyleArgs {
    /// Models to read, by name or unique id (default: every model of the project)
    pub models: Vec<String>,

    /// dbt project to read (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor)
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    /// Exit 1 when a model has something to change
    #[arg(long)]
    pub check: bool,

    /// How many models to read at once (default: 8, as tracing)
    #[arg(long, env = "DBT_S2_THREADS",
          value_parser = clap::value_parser!(u32).range(1..=64))]
    pub threads: Option<u32>,

    /// Write the text Refactor File would leave for each model that changes to
    /// <DIR>/<the model's path in the project>, and nothing else; a folder outside the
    /// project, made when missing
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,

    #[command(flatten)]
    pub settings: SettingsArgs,
}

/// The settings file the workspace's rules are read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsArg {
    /// `none`.
    NoFile,
    File(PathBuf),
}

fn parse_settings(value: &str) -> Result<SettingsArg, String> {
    match value {
        "" => Err("give a settings file, or `none`".to_string()),
        "none" => Ok(SettingsArg::NoFile),
        file => Ok(SettingsArg::File(PathBuf::from(file))),
    }
}

#[derive(Debug, Args)]
pub struct SettingsArgs {
    /// The settings file the workspace's rules are read from, or `none` for no file
    /// (default: .vscode/settings.json of the project, else the first one in a folder
    /// above it, up to the folder that holds .git). Only the settings that name rules and
    /// values (`dbtS2.rules`, `dbtS2.style.*`) are taken from it
    #[arg(long, value_name = "FILE|none", value_parser = parse_settings)]
    pub settings: Option<SettingsArg>,
}

#[derive(Debug, Args)]
pub struct RulesArgs {
    /// dbt project whose rules to print (holds dbt_project.yml); it need not compile
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub settings: SettingsArgs,
}

#[derive(Debug, Args)]
pub struct DiagnoseArgs {
    /// Model files, as paths from the current folder or the project
    #[arg(required_unless_present = "all", conflicts_with = "all")]
    pub files: Vec<PathBuf>,

    /// dbt project the files belong to (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// Read the text of the one file named from standard input
    #[arg(long, requires = "files", conflicts_with = "all")]
    pub stdin: bool,

    /// Every model: its saved text read as if typed, compared with the saved file
    #[arg(long)]
    pub all: bool,

    /// With --all: write model names, results and differing problems to this file
    #[arg(long, requires = "all")]
    pub details: Option<PathBuf>,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor)
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,

    #[command(flatten)]
    pub settings: SettingsArgs,
}

#[derive(Debug, Args)]
pub struct HoverArgs {
    /// A file of the project, as a path from the current folder or the project
    pub file: PathBuf,

    /// The place, as <line>:<column>, both from 1
    #[arg(long, value_parser = read_place)]
    pub at: Place,

    /// dbt project the file belongs to (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// Read the text of the file from standard input
    #[arg(long)]
    pub stdin: bool,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor)
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,
}

#[derive(Debug, Args)]
pub struct SweepArgs {
    /// dbt project to sweep (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    /// How many places to ask at, spread over the project's files
    #[arg(long, default_value = "200",
          value_parser = clap::value_parser!(u32).range(1..=100_000))]
    pub positions: u32,

    /// The same seed picks the same files and places
    #[arg(long, default_value = "1")]
    pub seed: u64,

    #[command(flatten)]
    pub engine: EngineArgs,
}

#[derive(Debug, Args)]
pub struct RenameArgs {
    /// What to rename: <model>.<column>, <source>.<table>.<column>, or with --at a file
    /// of the project
    pub target: String,

    /// The new name
    pub new_name: String,

    /// The place of the name in the file, as <line>:<column>, both from 1
    #[arg(long, value_parser = read_place)]
    pub at: Option<Place>,

    /// Print the report and write nothing
    #[arg(long)]
    pub dry_run: bool,

    /// dbt project to rename in (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// Whether to use the warehouse columns kept for this project's connection (by
    /// dbt-s2 sync or the editor)
    #[arg(long, env = "DBT_S2_WAREHOUSE_COLUMNS", default_value = "kept")]
    pub warehouse_columns: WarehouseColumnsArg,
}

#[derive(Debug, Args)]
pub struct RunsArgs {
    /// dbt project whose runs to list (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    /// The project's cache folder, where the list is kept
    /// (default: ~/.cache/dbt-s2/projects/<project>-<hash>)
    #[arg(long, env = "DBT_S2_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct OutcomeArgs {
    /// The run's target folder, with run_results.json and manifest.json
    #[arg(long)]
    pub target_path: PathBuf,

    /// When the run started, RFC 3339 (2026-12-06T14:01:50+01:00)
    #[arg(long, value_parser = read_time)]
    pub started: chrono::DateTime<chrono::FixedOffset>,

    /// When the run ended, RFC 3339 (default: when the results file was written, else
    /// now)
    #[arg(long, value_parser = read_time)]
    pub ended: Option<chrono::DateTime<chrono::FixedOffset>>,

    /// dbt's exit code
    #[arg(long = "exit")]
    pub exit_code: i32,

    /// dbt project the run built (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,
}

fn read_time(text: &str) -> Result<chrono::DateTime<chrono::FixedOffset>, String> {
    chrono::DateTime::parse_from_rfc3339(text)
        .map_err(|error| format!("{text:?} is no RFC 3339 time: {error}"))
}

#[derive(Debug, Args)]
pub struct FunctionsArgs {
    /// A function; without one, every function is listed
    pub name: Option<String>,
}

/// A line and a column, both from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub line: u32,
    pub column: u32,
}

fn read_place(text: &str) -> Result<Place, String> {
    let wrong = || format!("{text:?} is no <line>:<column>, both from 1");
    let (line, column) = text.split_once(':').ok_or_else(wrong)?;
    let line: u32 = line.trim().parse().map_err(|_| wrong())?;
    let column: u32 = column.trim().parse().map_err(|_| wrong())?;
    match (line, column) {
        (0, _) | (_, 0) => Err(wrong()),
        _ => Ok(Place { line, column }),
    }
}

#[derive(Debug, Args)]
pub struct FormatArgs {
    /// SQL files, as paths from the current folder or the project
    #[arg(required = true)]
    pub files: Vec<PathBuf>,

    /// dbt project the files belong to: sqlfmt is started there
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    /// The sqlfmt program (default: sqlfmt on the PATH)
    #[arg(long, env = "DBT_S2_SQLFMT")]
    pub sqlfmt: Option<PathBuf>,

    /// One argument for sqlfmt, before the `-` that makes it read standard input;
    /// repeat for several
    #[arg(long = "sqlfmt-arg", allow_hyphen_values = true)]
    pub sqlfmt_args: Vec<String>,

    /// Write nothing; exit 1 when a file would change or cannot be formatted
    #[arg(long, conflicts_with = "diff")]
    pub check: bool,

    /// Write nothing; print a unified diff of what would change
    #[arg(long)]
    pub diff: bool,
}

#[derive(Debug, Args)]
pub struct PingArgs {
    /// dbt project whose profile says where to connect (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// The SingleStore driver file (libadbc_driver_singlestore.so), an absolute path;
    /// searched before the bundled location
    #[arg(long, env = "DBT_S2_DRIVER")]
    pub driver: Option<PathBuf>,

    /// Print the statements that would be sent, as SQL ending in `;`, and open no
    /// connection
    #[arg(long, env = "DBT_S2_PRINT_SQL")]
    pub print_sql: bool,
}

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// dbt project whose sources and profile are used (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// The SingleStore driver file (libadbc_driver_singlestore.so), an absolute path;
    /// searched before the bundled location
    #[arg(long, env = "DBT_S2_DRIVER")]
    pub driver: Option<PathBuf>,

    /// Print the statements that would be sent, as SQL ending in `;`, and open no
    /// connection
    #[arg(long, env = "DBT_S2_PRINT_SQL")]
    pub print_sql: bool,

    /// Write the report (Markdown) to this file instead of stdout
    #[arg(long, env = "DBT_S2_REPORT")]
    pub report: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PreviewVariantArg {
    /// The incremental run when the model's own table exists, else the full refresh
    Auto,
    /// As a normal run of an incremental model (`is_incremental()` true)
    Incremental,
    /// As `--full-refresh` renders it
    FullRefresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PreviewOutputArg {
    /// Aligned columns, numbers right-aligned, NULL for null, long text shortened
    Table,
    /// Comma-separated, a header row first, every value whole, NULL as an empty field
    Csv,
    /// The result page the editor shows
    Json,
}

#[derive(Debug, Args)]
pub struct PreviewArgs {
    /// Model name or unique id, e.g. order_payments
    pub model: String,

    /// dbt project whose model and profile are used (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// Preview this CTE of the model's main query instead of the whole model
    #[arg(long)]
    pub cte: Option<String>,

    /// Which render of an incremental model to run
    #[arg(long, default_value = "auto")]
    pub variant: PreviewVariantArg,

    /// Rows to show at most, 1 to 5,000
    #[arg(long, env = "DBT_S2_ROW_LIMIT", default_value = "200",
          value_parser = clap::value_parser!(u32).range(1..=5000))]
    pub limit: u32,

    /// Seconds after which the statement is stopped, 1 to 600
    #[arg(long, env = "DBT_S2_TIMEOUT_SECONDS", default_value = "60",
          value_parser = clap::value_parser!(u32).range(1..=600))]
    pub timeout: u32,

    /// How to print the rows
    #[arg(long, default_value = "table")]
    pub output: PreviewOutputArg,

    /// The SingleStore driver file (libadbc_driver_singlestore.so), an absolute path;
    /// searched before the bundled location
    #[arg(long, env = "DBT_S2_DRIVER")]
    pub driver: Option<PathBuf>,

    /// Print the statements that would be sent (the table lookup and the preview), as
    /// SQL ending in `;`, and open no connection; every table is assumed to exist
    #[arg(long, env = "DBT_S2_PRINT_SQL")]
    pub print_sql: bool,

    /// Read a missing upstream model from its table under this target (a shared
    /// build), when that table exists
    #[arg(long, env = "DBT_S2_FALLBACK_TARGET")]
    pub fallback_target: Option<String>,

    /// Upstream models computed on the fly at most, when their tables are missing;
    /// 0 stops at the first missing one
    #[arg(long, env = "DBT_S2_INLINE_LIMIT", default_value = "20",
          value_parser = clap::value_parser!(u32).range(0..=100))]
    pub inline_limit: u32,
}

#[derive(Debug, Args)]
pub struct ExplainArgs {
    /// Model name or unique id, e.g. order_payments
    pub model: String,

    /// The plan of this CTE of the model's main query instead of the whole model
    #[arg(long)]
    pub cte: Option<String>,

    /// dbt project whose model and profile are used (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// Seconds after which the statement is stopped on the warehouse, 1 to 600
    #[arg(long, env = "DBT_S2_TIMEOUT_SECONDS", default_value = "60",
          value_parser = clap::value_parser!(u32).range(1..=600))]
    pub timeout: u32,

    /// How to print the plan
    #[arg(long, default_value = "tree")]
    pub output: PlanOutputArg,

    /// The SingleStore driver file (libadbc_driver_singlestore.so), an absolute path;
    /// searched before the bundled location
    #[arg(long, env = "DBT_S2_DRIVER")]
    pub driver: Option<PathBuf>,

    /// Print the statements that would be sent, as SQL ending in `;`, and open no
    /// connection; every table is assumed to exist
    #[arg(long, env = "DBT_S2_PRINT_SQL")]
    pub print_sql: bool,

    /// Read a missing upstream model from its table under this target (a shared
    /// build), when that table exists
    #[arg(long, env = "DBT_S2_FALLBACK_TARGET")]
    pub fallback_target: Option<String>,
}

#[derive(Debug, Args)]
pub struct ProfileArgs {
    #[command(flatten)]
    pub plan: ExplainArgs,

    /// Run it: without this, only the question with the plan's estimate is printed
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PlanOutputArg {
    /// One line per step, indented; a flagged step's sentence below it
    Tree,
    /// SingleStore's JSON, as it gave it
    Json,
}

#[derive(Debug, Args)]
#[group(id = "which", required = true, multiple = false)]
pub struct CheckArgs {
    /// Model name or unique id, e.g. order_payments
    #[arg(group = "which")]
    pub model: Option<String>,

    /// Check every model of the project that is not ephemeral
    #[arg(long, group = "which")]
    pub all: bool,

    /// dbt project whose models and profile are used (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// The SingleStore driver file (libadbc_driver_singlestore.so), an absolute path;
    /// searched before the bundled location
    #[arg(long, env = "DBT_S2_DRIVER")]
    pub driver: Option<PathBuf>,

    /// Print the statements whose columns would be asked for, as SQL ending in `;`,
    /// and open no connection; every table is assumed to exist
    #[arg(long, env = "DBT_S2_PRINT_SQL")]
    pub print_sql: bool,

    /// Read a missing upstream model from its table under this target (a shared
    /// build), when that table exists
    #[arg(long, env = "DBT_S2_FALLBACK_TARGET")]
    pub fallback_target: Option<String>,
}

#[derive(Debug, Args)]
pub struct RelationsArgs {
    /// dbt project to resolve (holds dbt_project.yml)
    #[arg(long, env = "DBT_S2_PROJECT", default_value = ".")]
    pub project: PathBuf,

    #[command(flatten)]
    pub engine: EngineArgs,

    /// How to print the list
    #[arg(long, default_value = "text")]
    pub output: RelationsOutputArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RelationsOutputArg {
    /// One line per model: unique id, then database.table
    Text,
    /// One line of JSON: the target and, by unique id, database and table
    Json,
    /// As json, with where live mode would connect under the target, its password
    /// included: for dbt S2's own server, which reads it from a pipe
    #[value(hide = true)]
    Editor,
}

impl Command {
    /// The project source, for every command that reads a project.
    pub fn source(&self) -> Option<&SourceArgs> {
        match self {
            Command::Lsp(_)
            | Command::Ping(_)
            | Command::Sync(_)
            | Command::Preview(_)
            | Command::Relations(_)
            | Command::Check(_)
            | Command::Explain(_)
            | Command::Profile(_)
            | Command::Format(_)
            | Command::Hover(_)
            | Command::Complete(_)
            | Command::Rename(_)
            | Command::Functions(_)
            | Command::Runs(_)
            | Command::Outcome(_)
            | Command::Sweep(_)
            | Command::Style(_)
            | Command::Rules(_)
            | Command::Diagnose(_) => None,
            Command::Lineage(args) => Some(&args.source),
            Command::Trace(args) => Some(&args.source),
            Command::Impact(args) => Some(&args.source),
            Command::Corpus(args) => Some(&args.source),
            Command::Compiled(args) => Some(&args.source),
            Command::Lint(args) if args.explain.is_some() => None,
            Command::Lint(args) => Some(&args.source),
            Command::Chunks(args) => Some(&args.source),
        }
    }
}

/// The commands that write JSON with `--format json`; every other one is refused it on
/// the command line (`lineage` always writes it). `help` is clap's own.
const JSON_COMMANDS: [&str; 9] = [
    "trace", "impact", "corpus", "lint", "chunks", "style", "rules", "sweep", "lineage",
];

/// Commands that print text only, and what they print: told in the refusal.
const TEXT_ONLY: [(&str, &str); 5] = [
    ("diagnose", "one line per problem"),
    ("hover", "the card as Markdown"),
    ("complete", "one line per item"),
    (
        "functions",
        "one line per function, or the card of one as Markdown",
    ),
    ("format", "one line per file"),
];

/// What the command line says; `--format json` on the command line is refused where
/// the command writes no JSON (an environment variable meant for other commands is not).
pub fn read_arguments<I, T>(arguments: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let mut command = Cli::command();
    let matches = command.try_get_matches_from_mut(arguments)?;
    let cli =
        Cli::from_arg_matches(&matches).map_err(|error| error.format(&mut command))?;
    let Some((name, given)) = matches.subcommand() else {
        return Ok(cli);
    };
    let asked_on_command_line = [given, &matches]
        .iter()
        .any(|found| found.value_source("format") == Some(ValueSource::CommandLine));
    if asked_on_command_line
        && cli.format == OutputFormat::Json
        && name != "help"
        && !JSON_COMMANDS.contains(&name)
    {
        let prints = TEXT_ONLY
            .iter()
            .find(|(command, _)| *command == name)
            .map_or_else(String::new, |(_, prints)| format!(": it prints {prints}"));
        return Err(command.error(
            clap::error::ErrorKind::ArgumentConflict,
            format!(
                "`dbt-s2 {name}` does not write JSON{prints}. \
                 `--format json` is for trace, impact, corpus, lint, chunks, style, rules and sweep."
            ),
        ));
    }
    Ok(cli)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exit::Exit;

    /// Built, so every subcommand also lists the global flags it accepts.
    fn every_level() -> Vec<(String, clap::Command)> {
        let mut root = Cli::command();
        root.build();
        let mut levels = vec![("dbt-s2".to_string(), root.clone())];
        for sub in root.get_subcommands() {
            levels.push((format!("dbt-s2 {}", sub.get_name()), sub.clone()));
        }
        levels
    }

    /// The codes a help text lists under `Exit codes:`, one per line, like `  3  cannot
    /// connect`; the lines that go on from one are skipped.
    fn listed_exit_codes(help: &str) -> Vec<u32> {
        help.lines()
            .skip_while(|line| *line != "Exit codes:")
            .skip(1)
            .take_while(|line| !line.trim().is_empty())
            .filter_map(|line| {
                line.strip_prefix("  ")?.split("  ").next()?.parse().ok()
            })
            .collect()
    }

    /// The codes a sentence names: `exit 1`, `Exit code 3`.
    fn exit_codes_named_in(text: &str) -> Vec<u32> {
        let words: Vec<&str> = text
            .split(|letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let mut named = Vec::new();
        for (at, word) in words.iter().enumerate() {
            if !word.eq_ignore_ascii_case("exit") {
                continue;
            }
            let after = match words.get(at + 1) {
                Some(&"code") => at + 2,
                _ => at + 1,
            };
            named.extend(words.get(after).and_then(|code| code.parse::<u32>().ok()));
        }
        named
    }

    #[test]
    fn exit_codes_are_read_from_the_lines_that_start_with_one() {
        let help = "Usage\n\nExit codes:\n  0  done\n  1  not done, because\n     of this\n  130  stopped\n\nMore";
        assert_eq!(listed_exit_codes(help), [0, 1, 130]);
        assert_eq!(listed_exit_codes("no list"), Vec::<u32>::new());
        assert_eq!(
            exit_codes_named_in("Exit 1 on an error; the exit code 3 too, exit soon"),
            [1, 3]
        );
    }

    #[test]
    fn help_documents_every_flag_env_variable_subcommand_and_exit_code() {
        let returned: Vec<u32> = Exit::ALL
            .iter()
            .map(|exit| u32::from(exit.code()))
            .collect();
        let root_help = Cli::command().render_long_help().to_string();
        assert_eq!(
            listed_exit_codes(&root_help),
            returned,
            "the root help lists the codes that main can return"
        );
        for (level, mut command) in every_level() {
            let help = command.render_long_help().to_string();
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                assert!(arg.get_help().is_some(), "{level}: {id} has no help text");
                if let Some(long) = arg.get_long() {
                    assert!(help.contains(&format!("--{long}")), "{level}: --{long}");
                }
                if let Some(env) = arg.get_env() {
                    let env = env.to_string_lossy();
                    assert!(help.contains(&format!("env: {env}")), "{level}: {env}");
                }
                let named = [arg.get_help(), arg.get_long_help()]
                    .into_iter()
                    .flatten()
                    .flat_map(|text| exit_codes_named_in(&text.to_string()));
                for code in named {
                    assert!(
                        returned.contains(&code),
                        "{level}: {id} names exit code {code}, which main cannot return"
                    );
                }
            }
            for code in listed_exit_codes(&help) {
                assert!(
                    returned.contains(&code),
                    "{level}: the help lists exit code {code}, which main cannot return"
                );
            }
            for sub in command.get_subcommands() {
                let name = sub.get_name();
                assert!(sub.get_about().is_some(), "{level}: {name} has no summary");
                assert!(help.contains(name), "{level}: {name} is not in the help");
            }
        }
    }

    #[test]
    fn ping_help_documents_environment_and_exit_codes() {
        let root = Cli::command().render_long_help().to_string();
        assert!(root.contains("3  cannot connect"), "{root}");
        let mut ping = Cli::command().find_subcommand("ping").unwrap().clone();
        let help = ping.render_long_help().to_string();
        for expected in [
            "DBT_S2_DRIVER",
            "DBT_S2_PRINT_SQL",
            "DBT_S2_VERBOSE",
            "SINGLESTORE_PASS",
            "--verbose",
            "3  cannot connect",
            "1  cannot go live",
            "<folder of dbt-s2>/../lib/dbt/",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 ping --help lacks {expected}"
            );
        }
        assert!(
            !help.contains("/usr/local/lib/dbt"),
            "dbt-s2 ping --help still names /usr/local/lib/dbt"
        );
    }

    #[test]
    fn sync_help_documents_report_print_sql_and_exit_codes() {
        let mut sync = Cli::command().find_subcommand("sync").unwrap().clone();
        let help = sync.render_long_help().to_string();
        for expected in [
            "--report",
            "--print-sql",
            "DBT_S2_REPORT",
            "<cache dir>/warehouse/",
            "information_schema.columns",
            "3  cannot connect",
            "1  cannot go live",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 sync --help lacks {expected}"
            );
        }
        for word in ["ADBC", "Arrow", "sidecar", "snapshot"] {
            assert!(!help.contains(word), "dbt-s2 sync --help says {word}");
        }
    }

    #[test]
    fn preview_help_documents_flags_exit_codes_and_plain_words() {
        let mut preview = Cli::command().find_subcommand("preview").unwrap().clone();
        let help = preview.render_long_help().to_string();
        for expected in [
            "--cte",
            "--variant",
            "--limit",
            "--timeout",
            "--output",
            "--print-sql",
            "--driver",
            "--env-file",
            ".devcontainer/.env",
            "auto",
            "incremental",
            "full-refresh",
            "table",
            "csv",
            "json",
            "3  cannot connect",
            "information_schema.tables",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 preview --help lacks {expected}"
            );
        }
        for word in ["ADBC", "Arrow", "sidecar", "snapshot"] {
            assert!(!help.contains(word), "dbt-s2 preview --help says {word}");
        }
    }

    #[test]
    fn lint_help_lists_the_rules_exit_codes_and_allow() {
        let mut lint = Cli::command().find_subcommand("lint").unwrap().clone();
        let help = lint.render_long_help().to_string();
        for expected in [
            s2_lint::Rule::describe_table().as_str(),
            "--explain",
            "--fail-on",
            "--skip",
            "--only",
            "--settings <FILE|none>",
            "meta: {dbt_s2: {allow: [chunk-group]}}",
            "Rules: built in, dbt_s2.yml",
            "rules_from",
            "0  nothing at or above --fail-on",
            "2  usage error",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 lint --help lacks {expected}"
            );
        }
        let examples = help
            .lines()
            .filter(|line| line.starts_with("  dbt-s2 lint"))
            .count();
        assert!(examples >= 3, "{help}");
    }

    #[test]
    fn style_help_documents_the_flags_the_json_fields_the_outcomes_and_the_exit_codes()
    {
        let mut style = Cli::command().find_subcommand("style").unwrap().clone();
        let help = style.render_long_help().to_string();
        for expected in [
            "--check",
            "--threads",
            "--out <DIR>",
            "--project",
            "--settings <FILE|none>",
            "--format json",
            "dbt_s2.yml",
            "Rules: built in, dbt_s2.yml",
            "rules_from ",
            "problems ",
            "load_problems",
            "write_failures",
            "models ",
            "totals ",
            "changed, nothing, nothing_proven,",
            "does_not_compile, failed",
            "jinja_block, macro_call, not_in_file, proof_failed, rule_refuses",
            "load_ms, ms",
            "Exit codes:",
            "0  every model was read; with --check, none would change",
            "1  with --check, a model would change; or a model failed",
            "2  usage error",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 style --help lacks {expected}"
            );
        }
        let examples = help
            .lines()
            .filter(|line| line.starts_with("  dbt-s2 style"))
            .count();
        assert!(examples >= 3, "{help}");
        for word in ["ADBC", "Arrow", "sidecar", "render", "AST"] {
            assert!(!help.contains(word), "dbt-s2 style --help says {word}");
        }
    }

    #[test]
    fn style_and_rules_help_say_what_the_house_rules_added() {
        let help_of = |name: &str| {
            let mut sub = Cli::command().find_subcommand(name).unwrap().clone();
            sub.render_long_help().to_string()
        };
        let style = help_of("style");
        for expected in [
            "extends:",
            "style.custom_rules",
            "By project-defined rules",
            "changed_by_project_rules",
            "places_by_project_rules",
        ] {
            assert!(
                style.contains(expected),
                "dbt-s2 style --help lacks {expected}"
            );
        }
        let rules = help_of("rules");
        for expected in [
            "dbtS2.style.extends",
            "dbtS2.style.customRules",
            "extends (scope, entry, kind: preset or",
            "custom_rules (rule, state, named_by, defined_in, others, mode, summary, match,",
            "singlestore, dbt-labs, ansi-sql, minimal",
        ] {
            let flat =
                |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                flat(&rules).contains(&flat(expected)),
                "dbt-s2 rules --help lacks {expected}"
            );
        }
    }

    #[test]
    fn rules_help_documents_the_places_the_json_fields_and_the_exit_codes() {
        let mut rules = Cli::command().find_subcommand("rules").unwrap().clone();
        let help = rules.render_long_help().to_string();
        for expected in [
            "--project",
            "--settings <FILE|none>",
            "--format json",
            "dbt_s2.yml",
            "dbt_s2.yaml",
            ".vscode/settings.json",
            "dbtS2.rules",
            "dbtS2.lint.disabledRules",
            "Your user settings in",
            "rules_from, rules (rule, group, state, named_by, others)",
            "values (value, in_force, named_by, others)",
            "problems (place, file, line, column, message)",
            "Exit codes:",
            "0  printed",
            "1  a settings file that cannot be read",
            "2  usage error",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 rules --help lacks {expected}"
            );
        }
        let examples = help
            .lines()
            .filter(|line| line.starts_with("  dbt-s2 rules"))
            .count();
        assert!(examples >= 3, "{help}");
        let root = Cli::command().render_long_help().to_string();
        assert!(root.contains("dbt-s2 rules --project ."), "{root}");
    }

    #[test]
    fn settings_names_a_file_or_none_and_nothing_else() {
        let settings = |given: &[&str]| {
            let mut arguments = vec!["dbt-s2", "rules"];
            arguments.extend(given);
            let cli = read_arguments(arguments).unwrap();
            let Command::Rules(args) = cli.command else {
                panic!("not rules");
            };
            args.settings.settings
        };
        assert_eq!(settings(&[]), None);
        assert_eq!(settings(&["--settings", "none"]), Some(SettingsArg::NoFile));
        assert_eq!(
            settings(&["--settings", "team/settings.json"]),
            Some(SettingsArg::File(PathBuf::from("team/settings.json")))
        );
        assert_eq!(
            settings(&["--settings", "./none"]),
            Some(SettingsArg::File(PathBuf::from("./none")))
        );
        let refused =
            read_arguments(["dbt-s2", "rules", "--settings", ""]).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("give a settings file, or `none`"),
            "{refused}"
        );
        for command in ["lint", "style"] {
            let read = read_arguments([
                "dbt-s2",
                command,
                "--project",
                "p",
                "--settings",
                "none",
            ]);
            assert!(read.is_ok(), "{command} takes --settings");
        }
    }

    #[test]
    fn style_takes_models_the_project_check_and_threads() {
        let cli = read_arguments([
            "dbt-s2",
            "style",
            "customer_orders",
            "dim_customer",
            "--project",
            "p",
            "--check",
            "--threads",
            "3",
            "--format",
            "json",
        ])
        .unwrap();
        let Command::Style(args) = cli.command else {
            panic!("not a style");
        };
        assert_eq!(args.models, ["customer_orders", "dim_customer"]);
        assert_eq!(args.project, PathBuf::from("p"));
        assert!(args.check);
        assert_eq!(args.threads, Some(3));
        assert_eq!(cli.format, OutputFormat::Json);
        for bad in ["0", "many", "65"] {
            let error =
                read_arguments(["dbt-s2", "style", "--threads", bad]).unwrap_err();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ValueValidation,
                "{bad}"
            );
        }
        let plain = read_arguments(["dbt-s2", "style"]).unwrap();
        let Command::Style(args) = plain.command else {
            panic!("not a style");
        };
        assert!(!args.check && args.models.is_empty() && args.threads.is_none());
    }

    #[test]
    fn diagnose_help_documents_both_forms_in_plain_words() {
        let mut diagnose = Cli::command().find_subcommand("diagnose").unwrap().clone();
        let help = diagnose.render_long_help().to_string();
        for expected in ["--stdin", "--all", "--details", "only typed", "Exit codes:"] {
            assert!(
                help.contains(expected),
                "dbt-s2 diagnose --help lacks {expected}"
            );
        }
        let lowered = help.to_lowercase();
        for word in ["render", "buffer", "draft", "token", "lsp", "scope"] {
            assert!(
                !lowered.contains(word),
                "dbt-s2 diagnose --help says {word}"
            );
        }
    }

    #[test]
    fn sweep_help_documents_the_numbers_the_flags_and_that_no_name_is_printed() {
        let mut sweep = Cli::command().find_subcommand("sweep").unwrap().clone();
        let help = sweep.render_long_help().to_string();
        for expected in [
            "--positions",
            "--seed",
            "--cache-dir",
            "--format json",
            "numbers and fixed words only",
            "where in the source code (file,",
            "non-ASCII text",
            "answered",
            "empty",
            "refused",
            "timeouts",
            "p50",
            "peak memory",
            "one-character edit",
            "Exit codes:",
            "2  usage error",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 sweep --help lacks {expected}"
            );
        }
        for word in ["ADBC", "Arrow", "sidecar"] {
            assert!(!help.contains(word), "dbt-s2 sweep --help says {word}");
        }
    }

    #[test]
    fn sweep_takes_the_project_the_positions_and_the_seed() {
        let cli = read_arguments([
            "dbt-s2",
            "sweep",
            "--project",
            "p",
            "--positions",
            "40",
            "--seed",
            "7",
            "--cache-dir",
            "c",
            "--format",
            "json",
        ])
        .unwrap();
        let Command::Sweep(args) = cli.command else {
            panic!("not a sweep");
        };
        assert_eq!(args.project, PathBuf::from("p"));
        assert_eq!((args.positions, args.seed), (40, 7));
        assert_eq!(args.engine.cache_dir, Some(PathBuf::from("c")));
        assert_eq!(cli.format, OutputFormat::Json);
        for bad in [["--positions", "0"], ["--positions", "many"]] {
            let error =
                read_arguments(["dbt-s2", "sweep", bad[0], bad[1]]).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
        }
    }

    #[test]
    fn format_help_documents_the_lines_and_exit_codes() {
        let mut format = Cli::command().find_subcommand("format").unwrap().clone();
        let help = format.render_long_help().to_string();
        for expected in [
            "--check",
            "--diff",
            "--sqlfmt",
            "--sqlfmt-arg",
            "--project",
            "formatted <file>",
            "unchanged <file>",
            "<file>: Not formatted: <why>",
            "1  a file could not be formatted",
        ] {
            assert!(
                help.contains(expected),
                "dbt-s2 format --help lacks {expected}"
            );
        }
    }

    #[test]
    fn json_is_refused_where_a_command_prints_text_only() {
        for (name, arguments) in [
            ("diagnose", vec!["diagnose", "x"]),
            ("hover", vec!["hover", "x", "--at", "1:1"]),
            ("complete", vec!["complete", "x", "--at", "1:1"]),
            ("functions", vec!["functions"]),
            ("format", vec!["format", "--project", ".", "x"]),
        ] {
            for before in [true, false] {
                let mut argv = vec!["dbt-s2"];
                let json = ["--format", "json"];
                argv.extend(if before { &json[..] } else { &[] });
                argv.extend(&arguments);
                argv.extend(if before { &[] } else { &json[..] });
                let error = read_arguments(&argv).unwrap_err();
                assert_eq!(
                    error.kind(),
                    clap::error::ErrorKind::ArgumentConflict,
                    "{argv:?}"
                );
                assert!(
                    error.to_string().contains(&format!(
                        "`dbt-s2 {name}` does not write JSON: it prints "
                    )),
                    "{argv:?}: {error}"
                );
            }
            let mut argv = vec!["dbt-s2"];
            argv.extend(&arguments);
            argv.extend(["--format", "text"]);
            assert!(read_arguments(&argv).is_ok(), "{argv:?}");
        }
        // Every other command is refused it too, not only the ones that say what they print.
        for argv in [
            vec!["dbt-s2", "runs", "--project", ".", "--format", "json"],
            vec!["dbt-s2", "ping", "--project", ".", "--format", "json"],
            vec!["dbt-s2", "sync", "--project", ".", "--format", "json"],
            vec!["dbt-s2", "--format", "json", "runs"],
        ] {
            let error = read_arguments(&argv).unwrap_err();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{argv:?}"
            );
            assert!(
                error
                    .to_string()
                    .contains("does not write JSON. `--format json` is for"),
                "{argv:?}: {error}"
            );
        }
        let mut root = Cli::command();
        root.build();
        for name in JSON_COMMANDS {
            assert!(root.find_subcommand(name).is_some(), "{name} is no command");
        }
        for argv in [
            vec!["dbt-s2", "lint", "--project", ".", "--format", "json"],
            vec!["dbt-s2", "--format", "json", "corpus", "--project", "."],
            vec![
                "dbt-s2",
                "trace",
                "--project",
                ".",
                "--model",
                "m",
                "--column",
                "c",
                "--format",
                "json",
            ],
        ] {
            assert!(read_arguments(&argv).is_ok(), "{argv:?}");
        }
    }

    #[test]
    fn version_is_the_extension_version() {
        let manifest = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../extension/package.json"
        );
        let package: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(manifest).unwrap()).unwrap();
        let error = Cli::try_parse_from(["dbt-s2", "--version"]).unwrap_err();
        assert_eq!(
            error.to_string().trim(),
            format!("dbt-s2 {}", package["version"].as_str().unwrap())
        );
    }

    #[test]
    fn help_exists_at_every_level() {
        let root = Cli::command();
        let mut names = vec![vec!["dbt-s2", "--help"]];
        for sub in root.get_subcommands() {
            names.push(vec!["dbt-s2", sub.get_name(), "--help"]);
        }
        assert_eq!(names.len(), 27);
        for argv in names {
            let error = Cli::try_parse_from(&argv).unwrap_err();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp,
                "{argv:?}"
            );
            assert!(error.to_string().contains("Examples:"), "{argv:?}");
        }
    }

    #[test]
    fn help_that_names_the_env_files_says_only_the_shell_sets_path_and_ld_names() {
        let mut helps = vec![Cli::command().render_long_help().to_string()];
        for name in ["preview", "ping", "sync"] {
            let mut sub = Cli::command().find_subcommand(name).unwrap().clone();
            helps.push(sub.render_long_help().to_string());
        }
        for help in helps {
            let text = help.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                text.contains(
                    "except for PATH and names that start with LD_: only your shell sets those"
                ),
                "{help}"
            );
        }
    }
}
