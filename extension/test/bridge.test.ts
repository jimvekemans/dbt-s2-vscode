import assert from "node:assert/strict";
import { test } from "node:test";
import { classifyRequestError, looksDisabled, noticeFor, parseWebviewMessage, type Failure } from "../src/bridge";

test("accepts the messages the webview sends", () => {
  assert.deepEqual(parseWebviewMessage({ type: "ready" }), { type: "ready" });
  assert.deepEqual(parseWebviewMessage({ type: "open", uri: "file:///p/models/a.sql" }), { type: "open", uri: "file:///p/models/a.sql" });
  assert.deepEqual(parseWebviewMessage({ type: "action", action: "installPackages" }), { type: "action", action: "installPackages" });
  assert.deepEqual(
    parseWebviewMessage({ type: "request", request: { node: "model.p.a", column: "id", upstream: 1, downstream: 2, extra: 1 } }),
    { type: "request", request: { node: "model.p.a", column: "id", upstream: 1, downstream: 2 } },
  );
  assert.deepEqual(
    parseWebviewMessage({ type: "request", request: { node: "model.p.a", column: null, upstream: 0, downstream: 0 } }),
    { type: "request", request: { node: "model.p.a", column: null, upstream: 0, downstream: 0 } },
  );
});

test("drops anything else", () => {
  for (const bad of [
    null,
    "ready",
    { type: "nope" },
    { type: "open", uri: "command:workbench.action.reloadWindow" },
    { type: "open", uri: "https://example.com" },
    { type: "action", action: "deleteEverything" },
    { type: "request", request: { node: "", column: null, upstream: 1, downstream: 1 } },
    { type: "request", request: { node: "a", column: 3, upstream: 1, downstream: 1 } },
    { type: "request", request: { node: "a", column: null, upstream: -1, downstream: 1 } },
    { type: "request", request: { node: "a", column: null, upstream: 1.5, downstream: 1 } },
    { type: "request", request: { node: "a", column: null, upstream: 1, downstream: 999 } },
  ]) {
    assert.equal(parseWebviewMessage(bad), undefined, JSON.stringify(bad));
  }
});

test("sorts request errors", () => {
  assert.equal(classifyRequestError({ code: -32803, message: "dbt S2 is still indexing the project." }), "indexing");
  assert.equal(classifyRequestError({ code: -32602, message: "no model matches the request" }), "noMatch");
  assert.equal(classifyRequestError({ code: -32603, message: "boom" }), "other");
  assert.equal(classifyRequestError(undefined), "other");
});

test("every notice says what to do next, in plain words", () => {
  const failures: Failure[] = [
    { cause: "noEditor" },
    { cause: "notModel", file: "a.yml" },
    { cause: "disabled", file: "a.sql" },
    { cause: "orphan", file: "a.sql" },
    { cause: "indexing", models: 1921 },
    { cause: "indexing", models: 0 },
    { cause: "packages" },
    { cause: "noServer", problem: "not found" },
    { cause: "serverError", message: "boom" },
  ];
  for (const failure of failures) {
    const notice = noticeFor(failure);
    assert.ok(notice.title.length > 0 && notice.body.length > 0);
    assert.doesNotMatch(`${notice.title} ${notice.body}`, /\b(scope|binding|open star|snapshot id|AST|LSP)\b/i);
  }
  assert.match(noticeFor({ cause: "indexing", models: 1921 }).body, /1,921 models/);
  assert.equal(noticeFor({ cause: "packages" }).actions[0].id, "installPackages");
});

test("spots models turned off in their config call", () => {
  assert.equal(looksDisabled("{{ config(materialized='table', enabled=false) }}\nselect 1"), true);
  assert.equal(looksDisabled("{{\n  config(\n    enabled = False\n  )\n}}"), true);
  assert.equal(looksDisabled("{{ config(enabled=true) }} -- enabled=false later"), false);
  assert.equal(looksDisabled("select 1"), false);
});
