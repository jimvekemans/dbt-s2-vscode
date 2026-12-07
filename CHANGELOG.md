# Changelog

## 0.5.0

Live mode, new:

- **Missing upstream models no longer stop a preview.** dbt S2 reads their tables under `dbtS2.live.fallbackTarget` (for example the team's nightly build `run`) and computes every other missing model on the fly, at most 20. The header says which: `2 tables from the shared build (run), 1 computed on the fly`. Past 20: `Cannot preview daily_revenue: 23 upstream models are not built, and dbt S2 computes at most 20 on the fly. Build them first:` and the `dbt run --select …` line. A missing source or seed still stops the preview. `dbt-s2 preview` takes `--fallback-target` and `--inline-limit`; `dbt-s2 relations` lists where each model lives under a target.
- **Check on save.** After each save of a model, and with *Check Model Against Warehouse*, SingleStore is asked whether it accepts the SQL. Its error lands on the line of the template, in its own words and with its number: `Unknown column 'o.statuss' in 'field list' (SingleStore 1054)`. A model it accepts shows SingleStore's types first in hover; `Lineage differs from the warehouse: …` warns when SingleStore returns other columns than dbt S2 traced. `dbtS2.live.checkOnSave` turns it off; `dbt-s2 check` does the same from a terminal.
- **Scratch SQL runs.** Alt+Enter or Ctrl+Enter in a scratch SQL file, or *Run* above a statement, runs the statement at the cursor with `ref` and `source` filled in; *Run Statement at Cursor* in the Command Palette.
- **Explain and Profile.** *Explain* (above a model and above each scratch statement) shows SingleStore's plan in the new **Query Plan** view, with the steps that move rows between leaves marked; *Open Raw Plan* shows SingleStore's own plan. *Profile Model* asks first (`Run and profile`), runs the query once and shows the rows and milliseconds of each step. `dbt-s2 explain` and `dbt-s2 profile --yes` do the same from a terminal.
- **A request asked before its save is read waits for it**, at most 5 seconds. Then: `Not sent: <file> changed since dbt S2 last read the project. Try again once it is read.` When the project does not compile now, the answer is immediate and says so.
- The plan header of a model with unsaved changes ends `last saved version`.
- Two settings, both of scope `resource`, so a repository's `.vscode/settings.json` can set them: `dbtS2.live.fallbackTarget` and `dbtS2.live.checkOnSave`.

Cards and problems:

- Values from the environment stay out more widely: a setting is decided field by field, and one that holds the value of an environment variable the project reads is not shown, whoever set it. Names (relation, schema, database, alias, `target.*`) are always shown.
