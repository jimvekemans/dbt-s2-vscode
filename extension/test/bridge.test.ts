import assert from "node:assert/strict";
import { test } from "node:test";
import { noLineageOf, noticeFor, parseWebviewMessage, type Failure } from "../src/bridge";
import type { NoLineage } from "../src/generated/NoLineage";
import type { NoLineageReason } from "../src/generated/NoLineageReason";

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

const noLineage = (reason: NoLineageReason): NoLineage => ({
  reason,
  file: reason === "indexing" || reason === "projectNotRead" ? null : "models/a.sql",
  error: reason === "loadFailed" ? "unknown function `x`" : null,
  message: `No lineage for models/a.sql (${reason}).`,
});

test("reads why a file has no lineage from the error, without guessing", () => {
  const data = noLineage("disabled");
  assert.deepEqual(noLineageOf({ code: -32803, message: data.message, data }), data);
  assert.equal(noLineageOf({ code: -32803, message: "still indexing" }), undefined);
  assert.equal(noLineageOf({ code: -32602, message: "no model matches the request", data: {} }), undefined);
  assert.equal(noLineageOf(undefined), undefined);
});

test("every notice says what to do next, in plain words", () => {
  const failures: Failure[] = [
    { cause: "noEditor" },
    ...(["indexing", "projectNotRead", "disabled", "notInProject", "loadFailed", "notCompiled"] as const).map(
      (reason): Failure => ({ cause: "noLineage", noLineage: noLineage(reason) }),
    ),
    { cause: "indexing", models: 1921 },
    { cause: "indexing", models: 0 },
    { cause: "packages" },
    { cause: "downloading" },
    { cause: "noServer", problem: "not found" },
    { cause: "serverError", message: "boom" },
  ];
  for (const failure of failures) {
    const notice = noticeFor(failure);
    assert.ok(notice.title.length > 0 && notice.body.length > 0);
    assert.doesNotMatch(`${notice.title} ${notice.body}`, /\b(scope|binding|open star|snapshot id|AST|LSP)\b/i);
  }
  assert.match(noticeFor({ cause: "indexing", models: 1921 }).body, /1,921 models/);
  assert.deepEqual(noticeFor({ cause: "downloading" }), {
    tone: "progress",
    title: "Downloading the dbt S2 server…",
    body: "This happens once after an install or an update. The lineage appears here as soon as it is ready.",
    actions: [],
  });
  assert.equal(noticeFor({ cause: "packages" }).actions[0].id, "installPackages");
  assert.equal(noticeFor({ cause: "noLineage", noLineage: noLineage("loadFailed") }).actions[0].id, "showProblems");
  assert.equal(noticeFor({ cause: "noLineage", noLineage: noLineage("projectNotRead") }).actions[0].id, "reindex");
});

