// Runs as out/test/modelNameText.test.mjs.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { copied, stemOf } from "../src/modelNameText";

const here = path.dirname(fileURLToPath(import.meta.url));
const manifest = JSON.parse(fs.readFileSync(path.join(here, "../../package.json"), "utf8"));

test("the name of a file is its name without folders and its last extension", () => {
  assert.equal(stemOf("/work/shop/models/staging/stg_orders.sql"), "stg_orders");
  assert.equal(stemOf("C:\\work\\shop\\seeds\\country_codes.csv"), "country_codes");
  assert.equal(stemOf("/work/shop/models/orders.v2.SQL"), "orders.v2");
});

test("a file that is no template and no seed has no name to copy", () => {
  assert.equal(stemOf("/work/shop/models/_models.yml"), undefined);
  assert.equal(stemOf("/work/shop/.sql"), undefined);
  assert.equal(stemOf("/work/shop/README"), undefined);
});

test("the status bar says what was copied", () => {
  assert.equal(copied("stg_orders"), "$(check) Copied stg_orders");
});

test("Copy Model Name is offered where a model's file is: the editor, its tab, the explorer and the palette", () => {
  const command = "dbtS2.copyModelName";
  const titles = new Map<string, string>(manifest.contributes.commands.map((entry: { command: string; title: string }) => [entry.command, entry.title]));
  assert.equal(titles.get(command), "Copy Model Name");
  for (const menu of ["editor/context", "editor/title/context", "explorer/context", "commandPalette"]) {
    const entry = (manifest.contributes.menus[menu] ?? []).find((item: { command: string }) => item.command === command);
    assert.ok(entry, `${menu} offers it`);
    assert.match(entry.when, /resourceExtname == \.sql/, `${menu} offers it on a .sql file`);
    assert.match(entry.when, /dbtS2\.(active|editorInProject)/, `${menu} offers it in a project`);
  }
});
