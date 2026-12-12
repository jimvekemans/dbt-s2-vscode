import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  FORCE_VARIABLE,
  HARNESS_VARIABLES,
  OPEN_ON_FIRST_START_SETTING,
  SHOWN_KEY,
  WALKTHROUGH_ID,
  isForced,
  shouldOpenGettingStarted,
  underTest,
  walkthroughTarget,
} from "../src/gettingStartedText";
import { NO_TOUR_MODEL, TOUR_STEPS, columnToTry, pickTourModel, tourScore } from "../src/tourText";

const read = (file: string) => fs.readFileSync(fileURLToPath(new URL(`../../${file}`, import.meta.url)), "utf8");
const fresh = { alreadyShown: false, setting: true, underTest: false };

test("the tour opens on a first start, with the setting on, outside a test", () => {
  assert.equal(shouldOpenGettingStarted(fresh), true);
});

test("the tour opens once: never again when it was shown", () => {
  assert.equal(shouldOpenGettingStarted({ ...fresh, alreadyShown: true }), false);
  assert.equal(shouldOpenGettingStarted({ ...fresh, alreadyShown: true, forced: true }), false);
});

test("the setting switches it off, and a force does not switch it back on", () => {
  assert.equal(shouldOpenGettingStarted({ ...fresh, setting: false }), false);
  assert.equal(shouldOpenGettingStarted({ ...fresh, setting: false, forced: true }), false);
});

test("it never opens under the end-to-end harness or the extension's tests, unless forced", () => {
  assert.equal(shouldOpenGettingStarted({ ...fresh, underTest: true }), false);
  assert.equal(shouldOpenGettingStarted({ ...fresh, underTest: true, forced: false }), false);
  assert.equal(shouldOpenGettingStarted({ ...fresh, underTest: true, forced: true }), true);
});

test("the harness is told by the variables it sets, and the test host by its extension mode", () => {
  assert.equal(underTest({}, false), false);
  assert.equal(underTest({ PATH: "/usr/bin", E2E_DRIVER: "" }, false), false);
  assert.equal(underTest({}, true), true);
  for (const name of HARNESS_VARIABLES) assert.equal(underTest({ [name]: "1" }, false), true, name);
  assert.equal(underTest({ E2E_OUT: "/tmp/out" }, false), true);
});

test("the harness variables are the ones e2e/launch.mjs and e2e/driver set", () => {
  const harness = ["e2e/launch.mjs", "e2e/driver/extension.cjs", "e2e/driver/control.cjs"].map(read).join("\n");
  for (const name of HARNESS_VARIABLES) assert.ok(harness.includes(name), `${name} is not set or read by the harness`);
});

test("only DBT_S2_OPEN_GETTING_STARTED=1 forces it", () => {
  assert.equal(FORCE_VARIABLE, "DBT_S2_OPEN_GETTING_STARTED");
  assert.equal(isForced({ [FORCE_VARIABLE]: "1" }), true);
  for (const value of [undefined, "", "0", "true", "yes"]) assert.equal(isForced({ [FORCE_VARIABLE]: value }), false, String(value));
});

test("the walkthrough is addressed by the publisher and name of the extension's own manifest", () => {
  assert.equal(walkthroughTarget({ publisher: "someone", name: "tool" }), `someone.tool#${WALKTHROUGH_ID}`);
  const manifest = JSON.parse(read("package.json"));
  assert.equal(walkthroughTarget(manifest), `${manifest.publisher}.${manifest.name}#dbtS2.gettingStarted`);
  assert.equal(walkthroughTarget({ publisher: "someone" }), undefined);
  assert.equal(walkthroughTarget({ name: "tool" }), undefined);
  assert.equal(walkthroughTarget({ publisher: "", name: "tool" }), undefined);
  assert.equal(walkthroughTarget({ publisher: 3, name: "tool" }), undefined);
});

test("the names the wrapper uses are the ones the manifest and the docs give", () => {
  assert.equal(SHOWN_KEY, "dbtS2.gettingStarted.shown");
  const manifest = JSON.parse(read("package.json"));
  assert.ok(`dbtS2.${OPEN_ON_FIRST_START_SETTING}` in manifest.contributes.configuration.properties);
  assert.equal(manifest.contributes.walkthroughs[0].id, WALKTHROUGH_ID);
});

test("the tour goes by payoff: what a model compiles to, a column's path, style, what changed, the rules, then further", () => {
  const manifest = JSON.parse(read("package.json"));
  const ids = manifest.contributes.walkthroughs[0].steps.map((step: { id: string }) => step.id);
  assert.deepEqual(ids, ["compiled-sql", "lineage", "refactor-file", "modified", "project-rules", "go-further"]);
  assert.ok(!ids.includes("open-project"), "the extension is already running in a project");
});

test("a step that needs a model has its own command, which ends in the command of the feature", () => {
  assert.deepEqual(Object.keys(TOUR_STEPS), ["compiled", "lineage", "refactor"]);
  assert.deepEqual(
    Object.values(TOUR_STEPS).map((step) => [step.command, step.then]),
    [
      ["dbtS2.tourCompiledSql", "dbtS2.openCompiledSql"],
      ["dbtS2.tourLineage", "dbtS2.showLineage"],
      ["dbtS2.tourRefactor", "dbtS2.refactorFile"],
    ],
  );
  assert.match(NO_TOUR_MODEL, /no model/);
});

test("the tour opens the model that shows it off: refs, Jinja and a short file", () => {
  const plain = "select 1 as one";
  const staging = "select order_id, amount\nfrom {{ source('shop', 'orders') }}";
  const mart = "select o.order_id, c.name\nfrom {{ ref('stg_orders') }} as o\njoin {{ ref('stg_customers') }} as c using (customer_id)";
  const long = `${mart}\n${"-- filler\n".repeat(60)}`;
  assert.ok(tourScore(mart) > tourScore(staging));
  assert.ok(tourScore(staging) > tourScore(plain));
  assert.ok(tourScore(mart) > tourScore(long), "a long file does not fit a screenshot");
  assert.equal(
    pickTourModel([
      { path: "a.sql", text: plain },
      { path: "b.sql", text: mart },
      { path: "c.sql", text: staging },
    ]),
    "b.sql",
  );
  assert.equal(pickTourModel([{ path: "x.sql", text: mart }, { path: "y.sql", text: mart }]), "x.sql", "the first of equals");
  assert.equal(pickTourModel([]), undefined);
});

test("the trace of the tour starts on the first plain column of the model, or on its alias", () => {
  const at = (sql: string) => {
    const offset = columnToTry(sql);
    return offset === undefined ? undefined : sql.slice(offset).match(/^\w+/)?.[0];
  };
  assert.equal(at("select order_id, status\nfrom x"), "order_id");
  assert.equal(at("select o.order_id, o.status from x as o"), "order_id");
  assert.equal(at("select c.name customer_name, 1 as one\nfrom x"), "customer_name");
  assert.equal(at("select\n    o.amount as total\nfrom x as o"), "total");
  assert.equal(at("{# a #}\n{{ config(materialized='table') }}\nselect distinct id from x"), "id");
  assert.equal(at("select count(*) n, status from x"), "status", "a call is skipped, the next item is tried");
  assert.equal(at("select * from x"), undefined);
  assert.equal(at("select 1"), undefined);
  assert.equal(at("with a as (select 1) select * from a"), undefined);
});
