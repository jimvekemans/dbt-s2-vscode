import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

// Runs as out/test/manifest.test.mjs: the extension's folder is two up.
const dir = (file: string) => fileURLToPath(new URL(`../../${file}`, import.meta.url));
const manifest = JSON.parse(fs.readFileSync(dir("package.json"), "utf8"));
const REPO = "https://github.com/jimvekemans/dbt-s2";

test("the package says who publishes it, under what licence, and where to find it", () => {
  assert.equal(manifest.name, "dbt-s2");
  assert.equal(manifest.publisher, "jimvekemans");
  assert.equal("private" in manifest, false, "vsce refuses a private package");
  assert.equal(manifest.license, "SEE LICENSE IN LICENSE.txt");
  assert.equal(manifest.repository.type, "git");
  assert.equal(manifest.repository.url, `${REPO}.git`);
  assert.equal(manifest.homepage, REPO);
  assert.equal(manifest.bugs.url, `${REPO}/issues`);
  assert.deepEqual(manifest.keywords, ["dbt", "singlestore", "sql", "lineage", "jinja"]);
  assert.deepEqual(manifest.extensionKind, ["workspace"], "it reads the project's files and starts programs: it runs where the folder is");
  const allowed = ["Programming Languages", "Snippets", "Linters", "Formatters", "Visualization"];
  assert.ok(manifest.categories.length > 0 && manifest.categories.every((c: string) => allowed.includes(c)), manifest.categories.join(", "));
});

test("the icon is a 256 by 256 PNG that ships", () => {
  assert.equal(manifest.icon, "media/icon.png");
  const png = fs.readFileSync(dir(manifest.icon));
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  assert.equal(png.readUInt32BE(16), 256);
  assert.equal(png.readUInt32BE(20), 256);
  assert.ok(ignoreRules().includes("!media/**"));
});

function ignoreRules(): string[] {
  return fs.readFileSync(dir(".vscodeignore"), "utf8").split("\n").map((l) => l.trim());
}

test("the package keeps the list of downloads and the texts that must travel with it", () => {
  const rules = ignoreRules();
  for (const file of ["binaries.json", "CHANGELOG.md", "LICENSE.txt", "THIRD-PARTY-NOTICES.txt"]) {
    assert.ok(rules.includes(`!${file}`), file);
  }
});

test("the extension is found by its id: publisher.name", () => {
  const id = `${manifest.publisher}.${manifest.name}`;
  assert.equal(manifest.contributes.configurationDefaults["[jinja-sql]"]["editor.defaultFormatter"], id);
  const suite = fs.readFileSync(dir("e2e/suite.cjs"), "utf8");
  assert.ok(suite.includes(`getExtension("${id}")`));
  assert.ok(!suite.includes("dbt-s2.dbt-s2"));
});
