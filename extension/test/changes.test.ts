import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { isPlannedEdit, isPlannedRename, placeItems, renamedMessage } from "../src/changesText";
import type { ChangePlacesParams } from "../src/generated/ChangePlacesParams";

const read = (relative: string) => fs.readFileSync(new URL(relative, import.meta.url), "utf8");

const range = { start: { line: 2, character: 4 }, end: { line: 2, character: 31 } };
const place = (where: string, reason: string) => ({ uri: `file:///p/${where.split(":")[0]}`, range, place: where, reason });

const hubKey: ChangePlacesParams = {
  title: "Rename hub_customer.hub_customer_hkey to customer_hkey",
  edits: [{ uri: "file:///p/models/raw_vault/hub_customer.sql", range: { start: { line: 0, character: 7 }, end: { line: 0, character: 24 } }, newText: "hub_customer_hkey as customer_hkey" }],
  renamedFiles: [],
  byHand: [place("models/marts/customers_with_orders.sql:3:5", "{{ without_ghost_customer() }} writes hub_customer_hkey here.")],
  lookAt: [place("models/raw_vault/hub_customer.yml:5:40", "description: One row per customer.")],
  notes: ["hub_customer is built incrementally: build it once with --full-refresh."],
};

test("the message after the change is the golden's", () => {
  const golden = read("../../../server/fixtures/edit/goldens/changes.md");
  const message = renamedMessage(hubKey);
  assert.equal(message, "Renamed. 1 place to change by hand, 1 to look at.");
  assert.ok(golden.includes(`\`${message}\``));
  assert.equal(renamedMessage({ ...hubKey, lookAt: [] }), "Renamed. 1 place to change by hand.");
  assert.equal(renamedMessage({ ...hubKey, byHand: [hubKey.byHand[0], hubKey.byHand[0]], lookAt: [] }), "Renamed. 2 places to change by hand.");
  assert.equal(renamedMessage({ ...hubKey, byHand: [] }), "Renamed. 1 place to look at.");
  assert.equal(renamedMessage({ ...hubKey, byHand: [], lookAt: [], notes: [] }), undefined);
});

test("show lists the places with their reasons, then the notes", () => {
  const items = placeItems(hubKey);
  assert.deepEqual(
    items.map((item) => [item.label, item.description]),
    [
      ["models/marts/customers_with_orders.sql:3:5", "change by hand"],
      ["models/raw_vault/hub_customer.yml:5:40", "look at"],
      ["After the rename", ""],
    ],
  );
  assert.equal(items[0].detail, hubKey.byHand[0].reason);
  assert.equal(items[2].uri, undefined);
});

test("the change is told by one of its edits or file renames", () => {
  const pathOf = (uri: string) => uri.replace("file://", "");
  const seen = { path: "/p/models/raw_vault/hub_customer.sql", line: 0, character: 7, text: "hub_customer_hkey as customer_hkey" };
  assert.ok(isPlannedEdit(hubKey, pathOf, seen));
  assert.ok(!isPlannedEdit(hubKey, pathOf, { ...seen, text: "h" }), "typing is no change of the rename");
  assert.ok(!isPlannedEdit(hubKey, pathOf, { ...seen, line: 1 }));
  const moved = { ...hubKey, renamedFiles: [{ oldUri: "file:///p/a.sql", newUri: "file:///p/b.sql" }] };
  assert.ok(isPlannedRename(moved, pathOf, "/p/a.sql", "/p/b.sql"));
  assert.ok(!isPlannedRename(moved, pathOf, "/p/b.sql", "/p/a.sql"));
});
