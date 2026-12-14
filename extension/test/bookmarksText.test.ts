// Runs as out/test/bookmarksText.test.mjs.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  MOST_BOOKMARKS,
  MOST_SQL_BYTES,
  SQL_TOO_LONG,
  addBookmark,
  bookmarkDocument,
  bookmarkPickItems,
  defaultName,
  listFull,
  parseStored,
  prepareBookmark,
  removeBookmark,
  renameBookmark,
  standardizeName,
  withBookmarks,
  type Bookmark,
} from "../src/bookmarksText";
import type { PreviewResult } from "../src/generated/PreviewResult";
import { parseResultsMessage } from "../src/results";

const here = path.dirname(fileURLToPath(import.meta.url));
const manifest = JSON.parse(fs.readFileSync(path.join(here, "../../package.json"), "utf8"));

const bookmark = (id: string, over: Partial<Bookmark> = {}): Bookmark => ({
  id,
  name: `query ${id}`,
  sql: "select 1",
  model: "stg_orders",
  cte: null,
  target: "dev",
  variant: "normal",
  savedAt: "2026-12-12T13:02:00.000Z",
  ...over,
});

test("a bookmark is named after what ran and where, unless the user says otherwise", () => {
  assert.equal(defaultName({ model: "stg_orders", cte: null, target: "dev" }), "stg_orders · dev");
  assert.equal(defaultName({ model: "stg_orders", cte: "renamed", target: "run" }), "stg_orders.renamed · run");
});

test("a name is one line of at most 120 characters, and white space alone is no name", () => {
  assert.equal(standardizeName("  late \n orders\t2026 "), "late orders 2026");
  assert.equal(standardizeName(" \n\t "), undefined);
  assert.equal(standardizeName("x".repeat(300))?.length, 120);
});

test("a bookmark keeps the statement as it was sent, with what it was sent for", () => {
  const result = { sql: "select * from `db`.`stg_orders` limit 201", model: "stg_orders", cte: "renamed", target: "dev", variant: "fullRefresh" } as PreviewResult & { sql: string };
  const made = prepareBookmark(result, "late orders", "id-1", new Date("2026-12-12T13:02:00Z"));
  assert.deepEqual(made, {
    id: "id-1",
    name: "late orders",
    sql: "select * from `db`.`stg_orders` limit 201",
    model: "stg_orders",
    cte: "renamed",
    target: "dev",
    variant: "fullRefresh",
    savedAt: "2026-12-12T13:02:00.000Z",
  });
});

test("the newest bookmark is first, and renaming or deleting touches only the one named", () => {
  const added = addBookmark([bookmark("a")], bookmark("b"), "shop");
  assert.equal(added.kind, "added");
  const list = added.kind === "added" ? added.bookmarks : [];
  assert.deepEqual(list.map((entry) => entry.id), ["b", "a"]);
  assert.deepEqual(renameBookmark(list, "a", "first").map((entry) => entry.name), ["query b", "first"]);
  assert.deepEqual(removeBookmark(list, "b").map((entry) => entry.id), ["a"]);
  assert.deepEqual(removeBookmark(list, "nobody"), list);
});

test("a full list and a statement that is too long are refused, each with its reason", () => {
  const full = Array.from({ length: MOST_BOOKMARKS }, (_, index) => bookmark(String(index)));
  assert.deepEqual(addBookmark(full, bookmark("one more"), "shop"), { kind: "refused", reason: listFull("shop") });
  const long = bookmark("long", { sql: "é".repeat(MOST_SQL_BYTES / 2 + 1) });
  assert.deepEqual(addBookmark([], long, "shop"), { kind: "refused", reason: SQL_TOO_LONG });
  const fits = bookmark("fits", { sql: "é".repeat(MOST_SQL_BYTES / 2) });
  assert.equal(addBookmark([], fits, "shop").kind, "added");
});

test("what the workspace state holds is read as bookmarks, and what is none is left out", () => {
  const good = bookmark("a");
  const stored = {
    "/work/shop": [good, { ...good, id: 7 }, { ...good, variant: "weird" }, { ...good, cte: 3 }, "text", null],
    "/work/empty": [{ nothing: true }],
    "/work/odd": "not a list",
  };
  assert.deepEqual(parseStored(stored), { "/work/shop": [good] });
  for (const nothing of [undefined, null, "x", 3, [good]]) assert.deepEqual(parseStored(nothing), {});
});

test("a project without bookmarks has no entry in the store", () => {
  const store = { "/work/shop": [bookmark("a")], "/work/other": [bookmark("b")] };
  assert.deepEqual(Object.keys(withBookmarks(store, "/work/shop", [])), ["/work/other"]);
  assert.deepEqual(withBookmarks(store, "/work/new", [bookmark("c")])["/work/new"].map((entry) => entry.id), ["c"]);
  assert.deepEqual(Object.keys(store), ["/work/shop", "/work/other"], "the store handed in is not changed");
});

test("the list shows the name, what ran where, and the first line of the statement that says something", () => {
  const [item] = bookmarkPickItems([bookmark("a", { name: "late orders", sql: "\n\n  select order_id\nfrom orders" })]);
  assert.equal(item.label, "late orders");
  assert.match(item.description, /^stg_orders · dev · 12 Dec 2026, \d\d:\d\d$/);
  assert.equal(item.detail, "select order_id");
  const [long] = bookmarkPickItems([bookmark("b", { sql: "x".repeat(500) })]);
  assert.equal(long.detail.length, 100);
  assert.ok(long.detail.endsWith("…"));
  const [undated] = bookmarkPickItems([bookmark("c", { savedAt: "not a date" })]);
  assert.equal(undated.description, "stg_orders · dev");
});

test("the opened document says where the statement came from, then holds it unchanged", () => {
  const text = bookmarkDocument(bookmark("a", { name: "late orders", cte: "renamed", sql: "select 1\nfrom dual" }));
  const lines = text.split("\n");
  assert.equal(lines[0], "-- late orders");
  assert.match(lines[1], /^-- What was sent for renamed in stg_orders, target dev, bookmarked 12 Dec 2026, \d\d:\d\d\.$/);
  assert.equal(lines.slice(2).join("\n"), "select 1\nfrom dual\n");
});

test("the Results panel may ask for a bookmark, and both commands are contributed where they work", () => {
  assert.deepEqual(parseResultsMessage({ type: "bookmark", sql: "drop table x" }), { type: "bookmark" });
  const titles = new Map<string, string>(manifest.contributes.commands.map((entry: { command: string; title: string }) => [entry.command, entry.title]));
  assert.equal(titles.get("dbtS2.bookmarkQuery"), "Bookmark Query");
  assert.equal(titles.get("dbtS2.showBookmarks"), "Show Bookmarks");
  const palette = new Map<string, string>(manifest.contributes.menus.commandPalette.map((entry: { command: string; when: string }) => [entry.command, entry.when]));
  assert.equal(palette.get("dbtS2.bookmarkQuery"), "dbtS2.hasResult");
  assert.equal(palette.get("dbtS2.showBookmarks"), "dbtS2.active");
});
