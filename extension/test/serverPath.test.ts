import assert from "node:assert/strict";
import { test } from "node:test";
import { chooseServerPath, expandPath } from "../src/serverPath";

const base = { extensionDir: "/ext", workspaceDir: "/ws", home: "/home/u", pathVar: "/usr/bin:/opt/s2/bin" };

test("the setting wins, with ~ and ${workspaceFolder} expanded", () => {
  const ok = (p: string) => p === "/home/u/bin/dbt-s2" || p === "/ext/server/bin/dbt-s2";
  assert.deepEqual(chooseServerPath({ ...base, setting: "~/bin/dbt-s2", isExecutable: ok }), {
    ok: true,
    path: "/home/u/bin/dbt-s2",
    from: "setting",
  });
  assert.equal(expandPath("${workspaceFolder}/server/target/release/dbt-s2", "/ws", "/h"), "/ws/server/target/release/dbt-s2");
  assert.equal(expandPath("tools/dbt-s2", "/ws", "/h"), "/ws/tools/dbt-s2");
});

test("a setting that points nowhere is an error, not a silent fallback", () => {
  const choice = chooseServerPath({ ...base, setting: "/nope/dbt-s2", isExecutable: () => true && false });
  assert.equal(choice.ok, false);
  assert.match(!choice.ok ? choice.problem : "", /dbtS2\.server\.path.*\/nope\/dbt-s2/);
});

test("then the bundled binary, then PATH in order", () => {
  assert.deepEqual(chooseServerPath({ ...base, setting: "", isExecutable: (p) => p === "/ext/server/bin/dbt-s2" || p === "/usr/bin/dbt-s2" }), {
    ok: true,
    path: "/ext/server/bin/dbt-s2",
    from: "bundled",
  });
  assert.deepEqual(chooseServerPath({ ...base, setting: undefined, isExecutable: (p) => p === "/opt/s2/bin/dbt-s2" }), {
    ok: true,
    path: "/opt/s2/bin/dbt-s2",
    from: "path",
  });
});

test("nothing found says what to set", () => {
  const choice = chooseServerPath({ ...base, setting: "  ", pathVar: undefined, isExecutable: () => false });
  assert.equal(choice.ok, false);
  assert.match(!choice.ok ? choice.problem : "", /Set dbtS2\.server\.path/);
});
