import assert from "node:assert/strict";
import * as crypto from "node:crypto";
import * as fs from "node:fs";
import * as http from "node:http";
import type { AddressInfo } from "node:net";
import * as os from "node:os";
import * as path from "node:path";
import { test, type TestContext } from "node:test";
import * as zlib from "node:zlib";
import {
  BinaryManager,
  DEFAULT_BASE_URL,
  DownloadError,
  isAllowedRedirect,
  isAllowedUrl,
  maxGzipBytes,
  loadManifest,
  managedPaths,
  parseManifest,
  type Asset,
  type FailureKind,
  type Manifest,
  type Progress,
} from "../src/binaryManager";

const VERSION = "0.9.1";
const TARGET = "linux-x64";

const sha = (bytes: Buffer) => crypto.createHash("sha256").update(bytes).digest("hex");

interface Fixture {
  content: Buffer;
  gz: Buffer;
  asset: Asset;
}

function fixture(file: string, content: Buffer): Fixture {
  const gz = zlib.gzipSync(content, { level: 9 });
  return { content, gz, asset: { file, sha256Gz: sha(gz), sha256: sha(content), size: content.length } };
}

const SERVER = fixture("dbt-s2-linux-x64.gz", Buffer.concat([Buffer.from("#!/bin/sh\n"), crypto.randomBytes(300_000)]));
const DRIVER = fixture("libadbc_driver_singlestore-linux-x64.so.gz", crypto.randomBytes(200_000));
const LICENSES = fixture("driver-LICENSES-linux-x64.txt.gz", Buffer.from("Apache-2.0\n".repeat(500)));
const BY_FILE = new Map([SERVER, DRIVER, LICENSES].map((f) => [f.asset.file, f]));

function manifest(baseUrl: string, overrides: Partial<Record<"server" | "driver" | "driverLicenses", Asset>> = {}): Manifest {
  return {
    version: VERSION,
    baseUrl,
    targets: {
      [TARGET]: { server: SERVER.asset, driver: DRIVER.asset, driverLicenses: LICENSES.asset, ...overrides },
    },
  };
}

type Handler = (req: http.IncomingMessage, res: http.ServerResponse) => void;

interface Site {
  base: string;
  /** Every request path, in order. */
  hits: string[];
  /** Requests whose connection closed before the response ended. */
  aborted: Promise<void>;
}

async function serve(t: TestContext, handler?: Handler): Promise<Site> {
  const hits: string[] = [];
  let markAborted!: () => void;
  const aborted = new Promise<void>((resolve) => (markAborted = resolve));
  const server = http.createServer((req, res) => {
    hits.push(req.url ?? "");
    res.on("close", () => {
      if (!res.writableEnded) markAborted();
    });
    (handler ?? release)(req, res);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => {
    server.closeAllConnections();
    server.close();
  });
  return { base: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, hits, aborted };
}

function sendGz(res: http.ServerResponse, file: string): void {
  const found = BY_FILE.get(file);
  if (!found) {
    res.writeHead(404).end("not here");
    return;
  }
  res.writeHead(200, { "content-length": found.gz.length, "content-type": "application/octet-stream" }).end(found.gz);
}

/** The release folder: `/v0.9.1/<file>`, each file as its gzip. */
const release: Handler = (req, res) => {
  if (req.url?.startsWith(`/v${VERSION}/`)) sendGz(res, path.posix.basename(req.url));
  else res.writeHead(404).end("not here");
};

function storage(t: TestContext): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-binaries-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function managerFor(
  t: TestContext,
  site: Site,
  options: { manifest?: Manifest; onProgress?: (p: Progress) => void; dir?: string; idleTimeoutMs?: number } = {},
) {
  const dir = options.dir ?? storage(t);
  const manager = new BinaryManager({
    storageDir: dir,
    manifest: options.manifest ?? manifest(site.base),
    target: TARGET,
    onProgress: options.onProgress,
    idleTimeoutMs: options.idleTimeoutMs,
  });
  return { dir, manager };
}

async function failure(promise: Promise<unknown>): Promise<DownloadError> {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof DownloadError, `expected a DownloadError, got ${String(error)}`);
    return error;
  }
  assert.fail("expected the download to fail");
}

function kind(error: DownloadError): FailureKind {
  return error.kind;
}

function leftovers(dir: string): string[] {
  return fs.readdirSync(dir, { recursive: true, encoding: "utf8" }).filter((f) => f.includes(".part-"));
}

const mode = (file: string) => fs.statSync(file).mode & 0o777;

test("the server arrives through a redirect, unzipped, executable, in the managed layout", async (t) => {
  const site = await serve(t, (req, res) => {
    if (req.url?.startsWith("/v0.9.1/")) {
      res.writeHead(302, { location: `/cdn/one/${path.posix.basename(req.url)}` }).end();
    } else if (req.url?.startsWith("/cdn/one/")) {
      res.writeHead(301, { location: `http://${req.headers.host}/cdn/two/${path.posix.basename(req.url)}` }).end();
    } else {
      sendGz(res, path.posix.basename(req.url ?? ""));
    }
  });
  const seen: Progress[] = [];
  const { dir, manager } = managerFor(t, site, { onProgress: (p) => seen.push(p) });
  const file = await manager.ensure("server");
  assert.equal(file, path.join(dir, "runtime", `v${VERSION}`, "bin", "dbt-s2"));
  assert.equal(file, managedPaths(dir, VERSION).server);
  assert.deepEqual(fs.readFileSync(file), SERVER.content);
  assert.equal(mode(file), 0o755);
  assert.deepEqual(leftovers(dir), []);
  assert.deepEqual(site.hits, [`/v${VERSION}/${SERVER.asset.file}`, `/cdn/one/${SERVER.asset.file}`, `/cdn/two/${SERVER.asset.file}`]);
  assert.ok(seen.length > 0 && seen.every((p) => p.part === "server" && p.total === SERVER.gz.length));
  assert.equal(seen.at(-1)?.received, SERVER.gz.length);
  assert.deepEqual(
    seen.map((p) => p.received),
    [...seen.map((p) => p.received)].sort((a, b) => a - b),
  );
  assert.equal(manager.has("server"), true);
});

test("a download without a length reports no total", async (t) => {
  const site = await serve(t, (_req, res) => {
    res.writeHead(200).end(SERVER.gz);
  });
  const seen: Progress[] = [];
  const { manager } = managerFor(t, site, { onProgress: (p) => seen.push(p) });
  await manager.ensure("server");
  assert.ok(seen.length > 0 && seen.every((p) => p.total === undefined));
});

test("what is already there is not fetched again, unless it is damaged", async (t) => {
  const site = await serve(t);
  const { dir, manager } = managerFor(t, site);
  const file = await manager.ensure("server");
  assert.equal(await manager.ensure("server"), file);
  assert.equal(site.hits.length, 1);

  fs.writeFileSync(file, SERVER.content.subarray(0, 1000), { mode: 0o755 });
  assert.equal(manager.has("server"), false, "a truncated file does not count");
  await manager.ensure("server");
  assert.deepEqual(fs.readFileSync(file), SERVER.content);

  fs.chmodSync(file, 0o644);
  assert.equal(manager.has("server"), false, "a server that cannot run does not count");
  await manager.ensure("server");
  assert.equal(mode(file), 0o755);
  assert.equal(site.hits.length, 3);
  assert.deepEqual(leftovers(dir), []);
});

test("the driver is fetched on its own, with its licences, beside the server's folders", async (t) => {
  const site = await serve(t);
  const { dir, manager } = managerFor(t, site);
  const server = await manager.ensure("server");
  assert.deepEqual(site.hits, [`/v${VERSION}/${SERVER.asset.file}`], "the server does not bring the driver");
  assert.equal(fs.existsSync(managedPaths(dir, VERSION).driver), false);
  assert.equal(manager.has("driver"), false);

  const driver = await manager.ensure("driver");
  assert.equal(driver, path.join(dir, "runtime", `v${VERSION}`, "lib", "dbt", "libadbc_driver_singlestore.so"));
  assert.equal(driver, path.join(path.dirname(path.dirname(server)), "lib", "dbt", "libadbc_driver_singlestore.so"), "where the server looks");
  assert.deepEqual(fs.readFileSync(driver), DRIVER.content);
  assert.equal(mode(driver), 0o644);
  const licences = path.join(path.dirname(driver), "LICENSES.txt");
  assert.deepEqual(fs.readFileSync(licences), LICENSES.content);
  assert.equal(mode(licences), 0o644);
  assert.equal(manager.has("driver"), true);
  assert.deepEqual(leftovers(dir), []);

  const seen: Progress[] = [];
  const again = managerFor(t, site, { dir, onProgress: (p) => seen.push(p) }).manager;
  fs.rmSync(licences);
  await again.ensure("driver");
  assert.equal(site.hits.filter((hit) => hit.endsWith(DRIVER.asset.file)).length, 1, "only the missing licences were fetched again");
  assert.ok(fs.existsSync(licences));
  assert.deepEqual(seen, [], "the licences are not reported as progress");
});

const wrongHash = "0".repeat(64);

for (const [label, change, expected] of [
  ["the compressed file does not match its checksum", { sha256Gz: wrongHash }, "checksum"],
  ["the unzipped file does not match its checksum", { sha256: wrongHash }, "checksum"],
  ["the unzipped file is shorter than the list says", { size: SERVER.asset.size + 1 }, "size"],
  ["the unzipped file is longer than the list says", { size: 1000 }, "size"],
] as const) {
  test(`a file that arrives wrong is refused and leaves nothing behind: ${label}`, async (t) => {
    const site = await serve(t);
    const { dir, manager } = managerFor(t, site, { manifest: manifest(site.base, { server: { ...SERVER.asset, ...change } }) });
    const error = await failure(manager.ensure("server"));
    assert.equal(kind(error), expected);
    assert.equal(error.detail.file, SERVER.asset.file);
    assert.equal(fs.existsSync(managedPaths(dir, VERSION).server), false);
    assert.deepEqual(leftovers(dir), []);
  });
}

test("a file that is not gzip data is refused, even with the right checksum", async (t) => {
  const junk = Buffer.from("this is not gzip data at all".repeat(40));
  const site = await serve(t, (_req, res) => {
    res.writeHead(200, { "content-length": junk.length }).end(junk);
  });
  const asset = { ...SERVER.asset, sha256Gz: sha(junk) };
  const { dir, manager } = managerFor(t, site, { manifest: manifest(site.base, { server: asset }) });
  assert.equal(kind(await failure(manager.ensure("server"))), "corrupt");
  assert.deepEqual(leftovers(dir), []);
});

test("an answer other than 200 names the status; nothing is written", async (t) => {
  const site = await serve(t, (_req, res) => {
    res.writeHead(404).end("no such release");
  });
  const { dir, manager } = managerFor(t, site);
  const error = await failure(manager.ensure("server"));
  assert.equal(kind(error), "http");
  assert.equal(error.detail.status, 404);
  assert.equal(error.detail.host, new URL(site.base).host);
  assert.equal(fs.existsSync(path.join(dir, "runtime")), false);
});

test("a server that cannot be reached is a network failure", async (t) => {
  const site = await serve(t);
  const closed = new URL(site.base);
  const port = await new Promise<number>((resolve) => {
    const probe = http.createServer().listen(0, "127.0.0.1", () => {
      const { port } = probe.address() as AddressInfo;
      probe.close(() => resolve(port));
    });
  });
  const { manager } = managerFor(t, site, { manifest: manifest(`http://${closed.hostname}:${port}`) });
  const error = await failure(manager.ensure("server"));
  assert.equal(kind(error), "network");
  assert.equal(error.detail.code, "ECONNREFUSED");
});

test("a connection that stops sending is given up on, and leaves nothing", async (t) => {
  const site = await serve(t, (_req, res) => {
    res.writeHead(200, { "content-length": SERVER.gz.length });
    res.write(SERVER.gz.subarray(0, 1000));
  });
  const { dir, manager } = managerFor(t, site, { idleTimeoutMs: 150 });
  const error = await failure(manager.ensure("server"));
  assert.equal(kind(error), "network");
  assert.equal(error.detail.code, "ETIMEDOUT");
  assert.deepEqual(leftovers(dir), []);
});

test("a redirect loop stops after five redirects", async (t) => {
  const site = await serve(t, (req, res) => {
    res.writeHead(302, { location: `/loop${(req.url ?? "").length}${req.url}` }).end();
  });
  const { manager } = managerFor(t, site);
  assert.equal(kind(await failure(manager.ensure("server"))), "redirects");
  assert.equal(site.hits.length, 6, "the first request and five redirects");
});

test("plain http is refused except to this computer, also in a redirect", async (t) => {
  const site = await serve(t, (_req, res) => {
    res.writeHead(302, { location: "http://downloads.example.invalid/dbt-s2.gz" }).end();
  });
  const direct = managerFor(t, site, { manifest: manifest("http://downloads.example.invalid/releases") });
  assert.equal(kind(await failure(direct.manager.ensure("server"))), "refused");
  const redirected = managerFor(t, site);
  const error = await failure(redirected.manager.ensure("server"));
  assert.equal(kind(error), "refused");
  assert.equal(error.detail.host, "downloads.example.invalid");
  for (const base of ["file:///etc", "ftp://localhost/releases", "not a url"]) {
    assert.equal(kind(await failure(managerFor(t, site, { manifest: manifest(base) }).manager.ensure("server"))), "refused", base);
  }
  assert.deepEqual(site.hits.length, 1, "only the redirecting request was sent");
});

test("an https address does not hand the request on to plain http, not even to this computer", () => {
  const https = new URL("https://mirror.example/dbt-s2.gz");
  assert.equal(isAllowedRedirect(https, new URL("https://other.example/x")), true);
  assert.equal(isAllowedRedirect(https, new URL("http://127.0.0.1:8080/x")), false);
  assert.equal(isAllowedRedirect(https, new URL("http://localhost/x")), false);
  assert.equal(isAllowedRedirect(new URL("http://127.0.0.1:8080/a"), new URL("http://localhost:9/x")), true, "a local mirror may stay local");
  assert.equal(isAllowedRedirect(new URL("http://127.0.0.1:8080/a"), new URL("http://downloads.example/x")), false);
});

test("bytes after the gzip of the file are not read to the end: the stream has a length of its own", async (t) => {
  const site = await serve(t, (_req, res) => {
    const extra = Buffer.alloc(maxGzipBytes(SERVER.asset.size) + 1000);
    res.writeHead(200, { "content-length": SERVER.gz.length + extra.length }).end(Buffer.concat([SERVER.gz, extra]));
  });
  const { dir, manager } = managerFor(t, site);
  assert.equal(kind(await failure(manager.ensure("server"))), "size");
  assert.deepEqual(leftovers(dir), []);
  assert.ok(maxGzipBytes(SERVER.asset.size) > SERVER.gz.length, "a good file is under the limit");
});

test("which addresses may be fetched", () => {
  for (const ok of ["https://github.com/a/b", "https://example.com:8443/x", "http://localhost:8080/x", "http://127.0.0.1/x", "http://[::1]:9/x"]) {
    assert.equal(isAllowedUrl(new URL(ok)), true, ok);
  }
  for (const no of ["http://github.com/a", "http://localhost.example.com/", "http://127.0.0.1.example.com/", "file:///etc/passwd", "ftp://localhost/x"]) {
    assert.equal(isAllowedUrl(new URL(no)), false, no);
  }
});

test("the base address of the setting wins over the list's; empty means the list's", async (t) => {
  const site = await serve(t);
  const dead = "http://127.0.0.1:1/never";
  const dir = storage(t);
  const withSetting = new BinaryManager({ storageDir: dir, manifest: manifest(dead), target: TARGET, baseUrl: () => `${site.base}/` });
  await withSetting.ensure("server");
  assert.equal(site.hits.length, 1, "a trailing slash is fine");
  for (const empty of ["", "  ", undefined]) {
    const manager = new BinaryManager({ storageDir: storage(t), manifest: manifest(site.base), target: TARGET, baseUrl: () => empty });
    await manager.ensure("server");
  }
  assert.equal(site.hits.length, 4);
});

test("calls that overlap share one download", async (t) => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => (release = resolve));
  const site = await serve(t, (_req, res) => {
    void gate.then(() => res.writeHead(200).end(SERVER.gz));
  });
  const { manager } = managerFor(t, site);
  const calls = [manager.ensure("server"), manager.ensure("server"), manager.ensure("server")];
  await new Promise((resolve) => setTimeout(resolve, 50));
  release();
  const paths = await Promise.all(calls);
  assert.equal(new Set(paths).size, 1);
  assert.equal(site.hits.length, 1);
  assert.equal(await manager.ensure("server"), paths[0]);
  assert.equal(site.hits.length, 1);
});

test("older runtime folders go after a download; other files stay", async (t) => {
  const site = await serve(t);
  const { dir, manager } = managerFor(t, site);
  const runtime = path.join(dir, "runtime");
  for (const old of ["v0.8.0/bin", "v0.9.0/lib/dbt", "v1.0.0/bin"]) fs.mkdirSync(path.join(runtime, old), { recursive: true });
  fs.writeFileSync(path.join(runtime, "v0.9.0/bin"), "x");
  fs.writeFileSync(path.join(runtime, "notes.txt"), "mine");
  const current = path.join(runtime, `v${VERSION}`, "bin");
  fs.mkdirSync(current, { recursive: true });
  const stale = path.join(current, "dbt-s2.part-1-aaaa");
  const fresh = path.join(current, "dbt-s2.part-2-bbbb");
  fs.writeFileSync(stale, "x");
  fs.writeFileSync(fresh, "x");
  const twoDaysAgo = new Date(Date.now() - 2 * 24 * 60 * 60 * 1000);
  fs.utimesSync(stale, twoDaysAgo, twoDaysAgo);

  await manager.ensure("server");
  assert.deepEqual(fs.readdirSync(runtime).sort(), ["notes.txt", `v${VERSION}`]);
  assert.equal(fs.existsSync(stale), false, "a leftover of a download that died long ago");
  assert.equal(fs.existsSync(fresh), true, "another window may be writing it right now");
});

test("cancelling stops the download, closes the connection and leaves nothing", async (t) => {
  const site = await serve(t, (_req, res) => {
    res.writeHead(200, { "content-length": SERVER.gz.length });
    res.write(SERVER.gz.subarray(0, 20_000));
  });
  const controller = new AbortController();
  const { dir, manager } = managerFor(t, site, { onProgress: (p) => p.received > 0 && controller.abort() });
  const error = await failure(manager.ensure("server", controller.signal));
  assert.equal(kind(error), "cancelled");
  await site.aborted;
  assert.equal(fs.existsSync(managedPaths(dir, VERSION).server), false);
  assert.deepEqual(leftovers(dir), []);
  assert.equal(manager.has("server"), false);
});

test("one caller cancelling does not stop the others; all cancelling does, and a later call starts afresh", async (t) => {
  let open!: () => void;
  let gate = new Promise<void>((resolve) => (open = resolve));
  const site = await serve(t, (_req, res) => {
    void gate.then(() => res.writeHead(200).end(SERVER.gz));
  });
  const { manager } = managerFor(t, site);
  const first = new AbortController();
  const cancelled = failure(manager.ensure("server", first.signal));
  const kept = manager.ensure("server");
  await new Promise((resolve) => setTimeout(resolve, 50));
  first.abort();
  assert.equal(kind(await cancelled), "cancelled");
  open();
  assert.deepEqual(fs.readFileSync(await kept), SERVER.content);
  assert.equal(site.hits.length, 1);

  fs.rmSync(manager.paths.server);
  gate = new Promise<void>((resolve) => (open = resolve));
  const a = new AbortController();
  const b = new AbortController();
  const both = [failure(manager.ensure("server", a.signal)), failure(manager.ensure("server", b.signal))];
  await new Promise((resolve) => setTimeout(resolve, 50));
  a.abort();
  b.abort();
  assert.deepEqual((await Promise.all(both)).map(kind), ["cancelled", "cancelled"]);
  assert.equal(await failure(manager.ensure("server", AbortSignal.abort())).then(kind), "cancelled", "already cancelled: nothing is sent");
  open();
  assert.deepEqual(fs.readFileSync(await manager.ensure("server")), SERVER.content);
});

test("a storage folder that cannot be written is a disk failure", async (t) => {
  const site = await serve(t);
  const dir = storage(t);
  const blocker = path.join(dir, "blocker");
  fs.writeFileSync(blocker, "a file where a folder should be");
  const { manager } = managerFor(t, site, { dir: path.join(blocker, "storage") });
  const error = await failure(manager.ensure("server"));
  assert.equal(kind(error), "disk");
});

function good(): Record<string, unknown> {
  return JSON.parse(JSON.stringify(manifest("https://github.com/jimvekemans/dbt-s2/releases/download")));
}

test("the list of downloads is read and checked", () => {
  const parsed = parseManifest(JSON.stringify(manifest("https://github.com/jimvekemans/dbt-s2/releases/download")));
  assert.equal(parsed.version, VERSION);
  assert.equal(parsed.targets[TARGET].driverLicenses.file, LICENSES.asset.file);
  assert.equal(parseManifest(JSON.stringify({ ...good(), extra: 1 })).version, VERSION, "unknown keys are ignored");

  const bad: [string, (m: any) => void][] = [
    ["a version that climbs out of its folder", (m) => (m.version = "../../etc")],
    ["no version", (m) => delete m.version],
    ["a base address that is not text", (m) => (m.baseUrl = 7)],
    ["no targets", (m) => (m.targets = [])],
    ["a target without a driver", (m) => delete m.targets[TARGET].driver],
    ["a file name with a slash", (m) => (m.targets[TARGET].server.file = "../server.gz")],
    ["a checksum that is not 64 hex digits", (m) => (m.targets[TARGET].server.sha256 = "abc")],
    ["a size that is not a whole number", (m) => (m.targets[TARGET].server.size = 1.5)],
    ["a size of zero", (m) => (m.targets[TARGET].driver.size = 0)],
  ];
  for (const [label, change] of bad) {
    const m = good();
    change(m);
    assert.throws(() => parseManifest(JSON.stringify(m)), (e: unknown) => e instanceof DownloadError && e.kind === "manifest", label);
  }
  assert.throws(() => parseManifest("{ not json"), (e: unknown) => e instanceof DownloadError && e.kind === "manifest");
});

test("a list without a base address downloads from the GitHub releases of dbt S2", () => {
  assert.equal(DEFAULT_BASE_URL, "https://github.com/jimvekemans/dbt-s2/releases/download");
  for (const baseUrl of [undefined, ""]) {
    const m = { ...good(), baseUrl };
    assert.equal(parseManifest(JSON.stringify(m)).baseUrl, DEFAULT_BASE_URL);
  }
});

test("the list is read from binaries.json beside the extension, or there is none", (t) => {
  const dir = storage(t);
  assert.equal(loadManifest(dir), undefined);
  fs.writeFileSync(path.join(dir, "binaries.json"), JSON.stringify(good()));
  assert.equal(loadManifest(dir)?.version, VERSION);
  fs.writeFileSync(path.join(dir, "binaries.json"), "{}");
  assert.throws(() => loadManifest(dir), (e: unknown) => e instanceof DownloadError && e.kind === "manifest");
});
