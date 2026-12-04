import assert from "node:assert/strict";
import { test } from "node:test";
import { listTargets, profileName } from "../src/profiles";
import { coverageMarkdown, openableLinks } from "../src/reports";
import { labelWords } from "../src/words";

test("report links point from the report file to the project, keeping the line", () => {
  const md = "[a](models/a.sql#L12) [b](./seeds/my file.csv) [c](https://x.y/z) [d](#top) [e](/abs/f.sql#L1) [f](file:///w/m/x.sql#L3,7)";
  assert.equal(
    openableLinks(md, "/work/shop/", "/home/u/storage/reports"),
    "[a](../../../../work/shop/models/a.sql#L12) [b](./seeds/my file.csv) [c](https://x.y/z) [d](#top) [e](/abs/f.sql#L1) [f](../../../../w/m/x.sql#L3,7)",
  );
  assert.equal(openableLinks("[b](seeds/my%20file.csv)", "/w", "/w/r"), "[b](../seeds/my%20file.csv)");
});

test("coverage report: counts, then gaps with reason and fix", () => {
  const md = coverageMarkdown("shop", {
    models: 12,
    compiled: 11,
    traced: 11,
    columns: 200,
    certainColumns: 190,
    uncertainColumns: 6,
    untracedColumns: 4,
    tracedShare: 0.98,
    untraced: [
      {
        node: "model.shop.a",
        display: "a",
        column: "x|y",
        reason: "source raw.t declares no columns",
        fix: "declare them",
        location: { uri: "file:///w/models/a.sql", range: { start: { line: 4, character: 0 }, end: { line: 4, character: 3 } } },
      },
    ],
    modelsNotCompiled: [],
    partialSources: [],
    stale: true,
  });
  assert.match(md, /^# Lineage coverage: shop/);
  assert.match(md, /\*\*98\.0% of columns traced\*\* across 12 models/);
  assert.match(md, /older than your last save/);
  assert.match(md, /\| \[a\]\(file:\/\/\/w\/models\/a\.sql#L5\) \| `x\\\|y` \| source raw\.t declares no columns \| declare them \|/);
  assert.match(md, /Columns not traced \(4, first 1\)/);
});

test("targets of the project's profile", () => {
  assert.equal(profileName("name: shop\nprofile: 'shop_s2'\n"), "shop_s2");
  const yml = [
    "other:",
    "  outputs:",
    "    nope: {}",
    "shop_s2:",
    "  target: dev",
    "  outputs:",
    "    dev:",
    "      type: singlestore",
    "      host: localhost",
    "    ci:",
    "      type: singlestore",
    "    # comment",
    "    \"prod\":",
    "      type: singlestore",
    "config:",
    "  send_anonymous_usage_stats: false",
  ].join("\n");
  assert.deepEqual(listTargets(yml, "shop_s2"), { targets: ["dev", "ci", "prod"], defaultTarget: "dev" });
  assert.deepEqual(listTargets(yml, "missing"), { targets: [] });
  assert.deepEqual(listTargets("p:\n  target: \"{{ env_var('T') }}\"\n  outputs:\n    a: {}\n", "p"), { targets: ["a"] });
});

test("label words", () => {
  assert.equal(labelWords("join_key"), "join key");
  assert.equal(labelWords("group key"), "grouped by");
  assert.equal(labelWords("Renamed"), "renamed");
});
