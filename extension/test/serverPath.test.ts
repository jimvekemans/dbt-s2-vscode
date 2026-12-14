import assert from "node:assert/strict";
import { test } from "node:test";
import { chooseDriver, chooseServerPath, expandPath } from "../src/serverPath";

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

const managed = { path: "/store/runtime/v0.9.1/bin/dbt-s2", autoDownload: true };

test("the downloaded server comes after the setting and the bundled one, and before PATH", () => {
  const inputs = { ...base, setting: "" };
  const has = (...files: string[]) => (p: string) => files.includes(p);
  assert.deepEqual(chooseServerPath({ ...inputs, managed, isExecutable: has(managed.path, "/usr/bin/dbt-s2") }), {
    ok: true,
    path: managed.path,
    from: "managed",
    download: false,
  });
  assert.deepEqual(chooseServerPath({ ...inputs, managed, isExecutable: has(managed.path, "/ext/server/bin/dbt-s2") }), {
    ok: true,
    path: "/ext/server/bin/dbt-s2",
    from: "bundled",
  });
  const withSetting = chooseServerPath({ ...inputs, setting: "/mine/dbt-s2", managed, isExecutable: has(managed.path, "/mine/dbt-s2") });
  assert.deepEqual(withSetting, { ok: true, path: "/mine/dbt-s2", from: "setting" });
  const missing = chooseServerPath({ ...inputs, setting: "/nope/dbt-s2", managed, isExecutable: has(managed.path) });
  assert.equal(missing.ok, false, "a setting that points nowhere is still an error");
});

test("a server that is not downloaded yet is fetched, unless downloads are off", () => {
  const inputs = { ...base, setting: "", isExecutable: (p: string) => p === "/usr/bin/dbt-s2" };
  assert.deepEqual(chooseServerPath({ ...inputs, managed }), { ok: true, path: managed.path, from: "managed", download: true });
  assert.deepEqual(chooseServerPath({ ...inputs, managed: { ...managed, autoDownload: false } }), {
    ok: true,
    path: "/usr/bin/dbt-s2",
    from: "path",
  });
  const nothing = chooseServerPath({ ...inputs, managed: { ...managed, autoDownload: false }, isExecutable: () => false });
  assert.equal(nothing.ok, false);
  assert.equal(
    !nothing.ok && nothing.problem,
    "The dbt S2 server has not been downloaded, and automatic downloads are off. Run dbt S2: Download Server and SingleStore Driver, or set dbtS2.server.path.",
  );
  assert.deepEqual(chooseServerPath({ ...inputs }), { ok: true, path: "/usr/bin/dbt-s2", from: "path" }, "no list of downloads: as before");
});

const driverBase = { serverPath: "/ext/server/bin/dbt-s2", setting: "", managed: undefined };
const DRIVER = "libadbc_driver_singlestore.so";

test("which driver goes live uses: the setting, one beside the server, the downloaded one", () => {
  const files = (...found: string[]) => (p: string) => found.includes(p);
  assert.deepEqual(chooseDriver({ ...driverBase, setting: "/mine/driver.so", managed, isFile: files() }), { kind: "given", path: "/mine/driver.so" });
  assert.deepEqual(chooseDriver({ ...driverBase, managed, isFile: files(`/ext/server/lib/dbt/${DRIVER}`) }), { kind: "found" });
  const there = `/store/runtime/v0.9.1/lib/dbt/${DRIVER}`;
  const driver = { path: there, autoDownload: true };
  assert.deepEqual(chooseDriver({ ...driverBase, managed: driver, isFile: files(`/usr/local/lib/dbt/${DRIVER}`, there) }), { kind: "managed", path: there, download: false });
  assert.deepEqual(chooseDriver({ ...driverBase, managed: driver, isFile: files(there) }), { kind: "managed", path: there, download: false });
  assert.deepEqual(chooseDriver({ ...driverBase, managed: driver, isFile: files() }), { kind: "managed", path: there, download: true });
  assert.deepEqual(chooseDriver({ ...driverBase, serverPath: undefined, managed: driver, isFile: files() }), { kind: "managed", path: there, download: true });
});

test("without downloads: the server reports a missing driver itself; with downloads off, we say how to get it", () => {
  assert.deepEqual(chooseDriver({ ...driverBase, isFile: () => false }), { kind: "none" });
  const off = chooseDriver({ ...driverBase, managed: { path: "/store/lib/dbt/x.so", autoDownload: false }, isFile: () => false });
  assert.deepEqual(off, {
    kind: "off",
    problem:
      "Cannot go live: the SingleStore driver is not on this computer, and automatic downloads are off. Run dbt S2: Download Server and SingleStore Driver, or set dbtS2.live.driverPath.",
  });
  const present = chooseDriver({ ...driverBase, managed: { path: "/store/lib/dbt/x.so", autoDownload: false }, isFile: (p) => p === "/store/lib/dbt/x.so" });
  assert.deepEqual(present, { kind: "managed", path: "/store/lib/dbt/x.so", download: false }, "off only stops fetching, not using");
});

test("on a machine no build runs on, a setting, a bundled binary or PATH still wins, and only then is the machine named", () => {
  const unsupported = "dbt S2 runs on Linux on x86-64, and this window runs on macOS (arm64).";
  const none = chooseServerPath({ ...base, setting: "", unsupported, isExecutable: () => false });
  assert.deepEqual(none, { ok: false, problem: unsupported, unsupported: true });
  assert.deepEqual(chooseServerPath({ ...base, setting: "/own/dbt-s2", unsupported, isExecutable: (p) => p === "/own/dbt-s2" }), {
    ok: true,
    path: "/own/dbt-s2",
    from: "setting",
  });
  assert.deepEqual(chooseServerPath({ ...base, setting: "", unsupported, isExecutable: (p) => p === "/opt/s2/bin/dbt-s2" }), {
    ok: true,
    path: "/opt/s2/bin/dbt-s2",
    from: "path",
  });
  const setNowhere = chooseServerPath({ ...base, setting: "/nope/dbt-s2", unsupported, isExecutable: () => false });
  assert.match(!setNowhere.ok ? setNowhere.problem : "", /dbtS2\.server\.path.*\/nope\/dbt-s2/);
});
