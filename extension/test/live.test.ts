import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { ConnectionState } from "../src/generated/ConnectionState";
import type { ConnectionTarget } from "../src/generated/ConnectionTarget";
import type { StatusParams } from "../src/generated/StatusParams";
import {
  checkNotice,
  columnsAsOf,
  consentKey,
  consentPrompt,
  describeStatus,
  isConsented,
  missingVariablesText,
  refusalText,
  resumeDecision,
  syncNotice,
  withConsent,
} from "../src/liveText";
import { LiveBeforeRestart, RunsInProgress } from "../src/restarts";

// Runs as out/test/live.test.mjs.
const MESSAGES = fileURLToPath(new URL("../../../server/fixtures/live/goldens/messages.md", import.meta.url));

/** The fenced text under `## <name>` in the goldens. */
function golden(name: string): string {
  const text = fs.readFileSync(MESSAGES, "utf8");
  const section = text.split(/^## /m).find((s) => s.startsWith(`${name}\n`));
  assert.ok(section, `no golden ${name}`);
  const match = /```\n([\s\S]*?)\n```/.exec(section);
  assert.ok(match, `golden ${name} has no fenced block`);
  return match[1];
}

const ready: Extract<ConnectionTarget, { kind: "ready" }> = {
  kind: "ready",
  host: "127.0.0.1",
  port: "3306",
  user: "dbt_s2_dev",
  profile: "live_shop",
  target: "default",
  database: "dbt_s2_fixture",
};

test("consent_is_keyed_by_host_port_user", () => {
  const accepted = withConsent([], ready);
  assert.equal(accepted.length, 1);
  assert.ok(isConsented(accepted, { ...ready, target: "run", profile: "other", database: "elsewhere" }));
  assert.ok(isConsented(accepted, { ...ready, host: "127.0.0.1" }));
  assert.ok(!isConsented(accepted, { ...ready, port: "3307" }));
  assert.ok(!isConsented(accepted, { ...ready, user: "dbt_s2_ro" }));
  assert.ok(!isConsented(accepted, { ...ready, host: "10.0.0.5" }));
  assert.deepEqual(withConsent(accepted, ready), accepted, "a second yes adds nothing");
  assert.notEqual(consentKey({ host: "a:1", port: "2", user: "u" }), consentKey({ host: "a", port: "1:2", user: "u" }));
});

test("the consent prompt built from a connection target equals the golden", () => {
  const prompt = consentPrompt(ready);
  assert.equal(`${prompt.message}\n\n${prompt.detail}`, golden("consent-prompt"));
  assert.equal(prompt.button, "Go live");
});

test("missing variables are named as the goldens say", () => {
  assert.equal(missingVariablesText(["SINGLESTORE_PASS"]), golden("missing-variable"));
  assert.equal(missingVariablesText(["SINGLESTORE_HOST", "SINGLESTORE_PASS"]), golden("missing-variables"));
  assert.equal(
    refusalText({ kind: "needsVariables", variables: ["SINGLESTORE_PASS"], message: "from the server" }),
    golden("missing-variable"),
  );
  assert.equal(refusalText({ kind: "notSingleStore", message: golden("not-singlestore") }), golden("not-singlestore"));
  assert.equal(refusalText(ready), undefined);
});

const offline: ConnectionState = { phase: "offline", target: "default", message: null, columnsReadAt: null, columnsAgeSeconds: null, conversionLevel: null };

function status(connection: Partial<ConnectionState>, certainShare = 0.988): StatusParams {
  return {
    phase: "ready",
    models: 1881,
    columns: 33746,
    tracedShare: 0.995,
    certainShare,
    connection: { ...offline, ...connection },
    placeholders: [],
    message: "Lineage ready: 1,881 models, 33,746 columns.",
    staleFiles: [],
  };
}

test("status offline: the share of certain columns, and what going live adds", () => {
  const view = describeStatus(status({}));
  assert.equal(view.text, "$(check) dbt S2 · 1,881 models · 98.8% certain · offline");
  assert.equal(view.background, undefined);
  assert.deepEqual(view.paragraphs, [
    "Lineage ready: 1,881 models, 33,746 columns.",
    "98.8% of columns are traced with certainty.",
    "Going live reads the missing source columns from the warehouse.",
    "Offline: no warehouse connection is used.",
  ]);
});

test("status connecting: a spinner and the server's words", () => {
  const view = describeStatus(status({ phase: "connecting", message: "Connecting to 127.0.0.1:3306 as dbt_s2_dev…" }));
  assert.equal(view.text, "$(loading~spin) dbt S2 · 1,881 models · 98.8% certain · connecting…");
  assert.deepEqual(view.paragraphs.slice(1), [
    "98.8% of columns are traced with certainty.",
    "Connecting to 127.0.0.1:3306 as dbt_s2_dev…",
  ]);
});

test("status live: the target, and when the columns were read", () => {
  const live = "Live on 127.0.0.1:3306 as dbt_s2_dev. dbt S2 only sends read-only statements.";
  const view = describeStatus(status({ phase: "live", message: live, columnsReadAt: "2026-12-07 09:12", columnsAgeSeconds: 4 }, 1));
  assert.equal(view.text, "$(check) dbt S2 · 1,881 models · 100.0% certain · live (default)");
  assert.deepEqual(view.paragraphs.slice(1), ["100.0% of columns are traced with certainty.", live, "Source columns as of Monday 09:12."]);
  assert.equal(describeStatus(status({ phase: "live", target: null })).text.endsWith("· live"), true);
});

test("status says how the warehouse converts values once it is known, live or kept", () => {
  const live = "Live on 127.0.0.1:3306 as dbt_s2_dev. dbt S2 only sends read-only statements.";
  const view = describeStatus(status({ phase: "live", message: live, columnsReadAt: "2026-12-07 09:12", columnsAgeSeconds: 4, conversionLevel: "8.0" }, 1));
  assert.deepEqual(view.paragraphs.slice(1), ["100.0% of columns are traced with certainty.", live, "Source columns as of Monday 09:12.", "The warehouse converts at level 8.0."]);
  const kept = describeStatus(status({ columnsReadAt: "2026-12-07 09:12", columnsAgeSeconds: 9 * 3600, conversionLevel: "6.5" }, 1));
  assert.equal(kept.paragraphs.at(-1), "The warehouse converts at level 6.5.");
  assert.ok(!describeStatus(status({}, 1)).paragraphs.some((paragraph) => paragraph.includes("converts")));
});

test("status failed: a warning icon and the server's message in the tooltip", () => {
  const message = "Cannot reach 127.0.0.1:3399 (connection refused). dbt S2 stays offline.";
  const view = describeStatus(status({ phase: "failed", message }));
  assert.equal(view.text, "$(warning) dbt S2 · 1,881 models · 98.8% certain · go live failed");
  assert.ok(view.paragraphs.includes(message));
  assert.ok(!view.paragraphs.includes("Going live reads the missing source columns from the warehouse."));
});

test("status offline with kept warehouse columns: their age, and no call to go live at 100%", () => {
  const view = describeStatus(status({ columnsReadAt: "2026-12-07 09:12", columnsAgeSeconds: 9 * 3600 }, 1));
  assert.equal(view.text, "$(check) dbt S2 · 1,881 models · 100.0% certain · offline");
  assert.deepEqual(view.paragraphs.slice(1), [
    "100.0% of columns are traced with certainty.",
    "Offline: no warehouse connection is used.",
    "Source columns as of Monday 09:12.",
  ]);
});

test("the age of warehouse columns: weekday within six days, a date after", () => {
  assert.equal(columnsAsOf("2026-12-05 18:40", 60), "Source columns as of Saturday 18:40.");
  assert.equal(columnsAsOf("2026-11-20 08:05", 15 * 86400), "Source columns as of 20 Nov 2026 08:05.");
  assert.equal(columnsAsOf("yesterday", 10), "Source columns as of yesterday.");
});

test("the sync notice speaks in the report's own numbers", () => {
  const sync = {
    markdown: "",
    tablesAsked: 5,
    found: 4,
    notFound: 1,
    declaredButAbsent: 1,
    undeclared: 8,
    certainFromYaml: 27 / 34,
    certainWithWarehouse: 1,
  };
  assert.equal(
    syncNotice(sync),
    "Warehouse columns read: 4 of 5 tables found. 100.0% of columns are now traced with certainty (79.4% from YAML alone).",
  );
  assert.equal(syncNotice({ ...sync, tablesAsked: 1, found: 1 }).startsWith("Warehouse columns read: 1 of 1 table found."), true);
});

test("nothing a user reads says ADBC, Arrow, sidecar or snapshot", () => {
  const texts = [
    consentPrompt(ready).detail,
    ...describeStatus(status({ columnsReadAt: "2026-12-07 09:12", columnsAgeSeconds: 1 })).paragraphs,
    fs.readFileSync(fileURLToPath(new URL("../../package.json", import.meta.url)), "utf8"),
  ];
  for (const text of texts) assert.doesNotMatch(text, /\b(adbc|arrow|sidecar|snapshot)\b/i);
});

test("check_notice_says_what_singlestore_said", () => {
  const columns = [{ name: "order_id", type: "bigint" }];
  const base = { model: "stg_orders", message: null, columns: [], sql: null };
  assert.equal(checkNotice({ ...base, outcome: "clean", columns }), "stg_orders: SingleStore accepts it: 1 column.");
  const rejected = golden("diagnostic-unknown-column");
  assert.equal(checkNotice({ ...base, outcome: "rejected", message: rejected }), `stg_orders: ${rejected}`);
  assert.equal(checkNotice({ ...base, outcome: "cancelled" }), "stg_orders: the check was replaced by a newer one.");
});

test("a_restart_goes_live_again_only_where_the_user_said_yes", () => {
  const accepted = withConsent([], ready);
  // Live on `default` before the restart, and the server resolves `default` again.
  const again = (target: ConnectionTarget, agreed = accepted) => resumeDecision(agreed, target, "shop", "default", "default");
  // The profile still connects where the user said yes to: live again, with no question.
  assert.deepEqual(again(ready), { kind: "resume" });
  assert.deepEqual(again({ ...ready, database: "elsewhere" }), { kind: "resume" });
  // Another host, port or user: it stays offline, and says why.
  for (const changed of [{ host: "10.0.0.9" }, { port: "3307" }, { user: "someone_else" }]) {
    const decision = again({ ...ready, ...changed });
    assert.equal(decision.kind, "stay-offline");
    assert.match(decision.kind === "stay-offline" ? decision.message : "", /^dbt S2 stays offline after restarting shop: its profile now connects to \S+:\d+ as \S+, which you did not say yes to\. Go live to be asked\.$/);
  }
  // A profile that cannot connect is told as going live tells it.
  const locked: ConnectionTarget = { kind: "needsVariables", variables: ["SINGLESTORE_PASS"], message: "" };
  assert.deepEqual(again(locked), { kind: "stay-offline", message: refusalText(locked) ?? "" });
  // Nothing was agreed to: nothing comes live by itself.
  assert.equal(again(ready, []).kind, "stay-offline");
  // Another target (the setting changed): choosing it is the user's act, so it stays offline, and says nothing. Not even
  // for a profile that cannot connect, nor for host, port and user that were not agreed to.
  assert.deepEqual(resumeDecision(accepted, { ...ready, target: "nightly" }, "shop", "default", "nightly"), { kind: "other-target" });
  assert.deepEqual(resumeDecision(accepted, ready, "shop", "default", "nightly"), { kind: "other-target" });
  assert.deepEqual(resumeDecision(accepted, locked, "shop", "default", "nightly"), { kind: "other-target" });
  assert.deepEqual(resumeDecision([], { ...ready, target: "nightly" }, "shop", "default", "nightly"), { kind: "other-target" });
  // The target it was live on is unknown: it is not resumed.
  assert.deepEqual(resumeDecision(accepted, ready, "shop", null, "default"), { kind: "other-target" });
});

test("a_was_live_note_is_taken_once_by_the_restart_that_set_it", () => {
  const notes = new LiveBeforeRestart();
  const restart = notes.restartBegins("/w/shop", "default");
  assert.notEqual(restart, undefined);
  const other = notes.restartBegins("/w/stock", "nightly");
  assert.deepEqual(notes.take("/w/shop", restart!), { liveOn: "default" });
  assert.equal(notes.take("/w/shop", restart!), undefined, "taken a second time");
  // Another project's restart cannot take it either.
  assert.equal(notes.take("/w/shop", other!), undefined);
  assert.deepEqual(notes.take("/w/stock", other!), { liveOn: "nightly" });
});

test("a_restart_after_the_user_went_offline_does_not_bring_the_project_live", () => {
  const notes = new LiveBeforeRestart();
  // Live on default; dbt S2 restarts the server, and its resume cannot start (Sync Catalog held the project).
  const first = notes.restartBegins("/w/shop", "default");
  notes.take("/w/shop", first!);
  // The user goes offline. Later dbt S2 restarts the server again, for a file in a new folder.
  const second = notes.restartBegins("/w/shop", undefined);
  assert.equal(second, undefined, "a restart of a project that is offline owes it no connection");
  assert.equal(notes.take("/w/shop", first!), undefined);
  // A restart that began while live, then one while offline: the second cannot read the note of the first.
  const live = notes.restartBegins("/w/shop", "default");
  const offline = notes.restartBegins("/w/shop", undefined);
  assert.equal(offline, undefined);
  assert.deepEqual(notes.take("/w/shop", live!), { liveOn: "default" });
});

test("going_live_going_offline_or_restarting_by_hand_cancels_a_pending_resume", () => {
  const notes = new LiveBeforeRestart();
  const restart = notes.restartBegins("/w/shop", "default");
  // While the restarted server reads the project, the user acts on the connection.
  notes.userActed("/w/shop");
  assert.equal(notes.take("/w/shop", restart!), undefined, "the resume still found its note");
  // Only that project's resume is cancelled.
  const shop = notes.restartBegins("/w/shop", "default");
  const stock = notes.restartBegins("/w/stock", "default");
  notes.userActed("/w/stock");
  assert.deepEqual(notes.take("/w/shop", shop!), { liveOn: "default" });
  assert.equal(notes.take("/w/stock", stock!), undefined);
});

test("a_restart_that_fails_leaves_no_note", () => {
  const notes = new LiveBeforeRestart();
  const failed = notes.restartBegins("/w/shop", "default");
  // The restart rejected: its note is taken and dropped, so the next restart finds none.
  notes.take("/w/shop", failed!);
  const next = notes.restartBegins("/w/shop", undefined);
  assert.equal(next, undefined);
  assert.equal(notes.take("/w/shop", failed!), undefined);
});

test("a_restart_for_routing_waits_for_the_run_and_happens_when_it_ended", async () => {
  const runs = new RunsInProgress();
  const restarted: string[] = [];
  let endRun!: () => void;
  let failStatement!: (error: Error) => void;
  const run = runs.around("/w/shop", () => new Promise<void>((resolve) => (endRun = resolve)));
  const statement = runs.around("/w/shop", () => new Promise<void>((_, reject) => (failStatement = reject)));
  // Two selector changes while it runs: the later one is the restart that waits.
  runs.afterRuns("/w/shop", () => restarted.push("shop, first change"));
  runs.afterRuns("/w/shop", () => restarted.push("shop"));
  // Nothing of the other project runs: its restart happens now.
  runs.afterRuns("/w/stock", () => restarted.push("stock"));
  assert.deepEqual(restarted, ["stock"]);
  endRun();
  await run;
  assert.deepEqual(restarted, ["stock"], "a statement of the project still runs");
  // A statement that fails has ended too.
  failStatement(new Error("The dbt S2 server is not running."));
  await assert.rejects(statement);
  assert.deepEqual(restarted, ["stock", "shop"]);
  // Once, and the next one is not held.
  runs.afterRuns("/w/shop", () => restarted.push("shop again"));
  assert.deepEqual(restarted, ["stock", "shop", "shop again"]);
});
