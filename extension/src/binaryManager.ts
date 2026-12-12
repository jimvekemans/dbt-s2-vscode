// Downloads the server and the SingleStore driver into the extension's storage folder.
// No `vscode` import: the tests run this under plain Node.

import * as crypto from "node:crypto";
import * as fs from "node:fs";
import * as http from "node:http";
import * as https from "node:https";
import * as path from "node:path";
import { Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import * as zlib from "node:zlib";
import { DRIVER_FILE } from "./serverPath";

/** The driver comes with its licence texts. */
export type Part = "server" | "driver";

/** One file of a release: stored gzipped; `size` is the length after unzipping. */
export interface Asset {
  file: string;
  sha256Gz: string;
  sha256: string;
  size: number;
}

export interface TargetAssets {
  server: Asset;
  driver: Asset;
  driverLicenses: Asset;
}

/** `binaries.json`, written at release time. */
export interface Manifest {
  version: string;
  baseUrl: string;
  targets: Record<string, TargetAssets>;
}

export type FailureKind = "network" | "http" | "refused" | "redirects" | "checksum" | "size" | "corrupt" | "disk" | "cancelled" | "manifest";

export class DownloadError extends Error {
  constructor(
    readonly kind: FailureKind,
    message: string,
    readonly detail: { host?: string; file?: string; status?: number; code?: string } = {},
  ) {
    super(message);
    this.name = "DownloadError";
  }
}

/** Bytes of the compressed download so far; `total` is unknown without a length. */
export interface Progress {
  part: Part;
  received: number;
  total: number | undefined;
}

export interface ManagedPaths {
  root: string;
  server: string;
  driver: string;
  licenses: string;
}

export const DEFAULT_BASE_URL = "https://github.com/jimvekemans/dbt-s2/releases/download";

const MAX_REDIRECTS = 5;
const IDLE_TIMEOUT_MS = 30_000;
const STALE_TEMP_MS = 24 * 60 * 60 * 1000;
const LOCAL_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]"]);

const manifestProblem = (why: string): never => {
  throw new DownloadError("manifest", `binaries.json: ${why}`);
};

function parseAsset(value: unknown, where: string): Asset {
  const a = (value ?? {}) as Record<string, unknown>;
  if (typeof a.file !== "string" || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(a.file)) manifestProblem(`${where} has no usable file name`);
  for (const key of ["sha256Gz", "sha256"] as const) {
    if (typeof a[key] !== "string" || !/^[0-9a-f]{64}$/i.test(a[key] as string)) manifestProblem(`${where}.${key} is not a SHA-256`);
  }
  if (typeof a.size !== "number" || !Number.isInteger(a.size) || a.size <= 0) manifestProblem(`${where}.size is not a length`);
  return {
    file: a.file as string,
    sha256Gz: (a.sha256Gz as string).toLowerCase(),
    sha256: (a.sha256 as string).toLowerCase(),
    size: a.size as number,
  };
}

export function parseManifest(text: string): Manifest {
  let raw: Record<string, unknown>;
  try {
    raw = JSON.parse(text);
  } catch {
    return manifestProblem("it is not JSON");
  }
  if (typeof raw?.version !== "string" || !/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(raw.version)) manifestProblem("version is missing or odd");
  if (raw.baseUrl !== undefined && typeof raw.baseUrl !== "string") manifestProblem("baseUrl is not text");
  const rawTargets = raw.targets as Record<string, Record<string, unknown>> | undefined;
  if (typeof rawTargets !== "object" || rawTargets === null || Array.isArray(rawTargets)) manifestProblem("targets is missing");
  const targets: Record<string, TargetAssets> = {};
  for (const [name, target] of Object.entries(rawTargets ?? {})) {
    targets[name] = {
      server: parseAsset(target?.server, `${name}.server`),
      driver: parseAsset(target?.driver, `${name}.driver`),
      driverLicenses: parseAsset(target?.driverLicenses, `${name}.driverLicenses`),
    };
  }
  if (Object.keys(targets).length === 0) manifestProblem("targets is empty");
  return { version: raw.version as string, baseUrl: (raw.baseUrl as string | undefined)?.trim() || DEFAULT_BASE_URL, targets };
}

/** `binaries.json` in the extension's folder; undefined when the extension has none. */
export function loadManifest(extensionDir: string): Manifest | undefined {
  let text: string;
  try {
    text = fs.readFileSync(path.join(extensionDir, "binaries.json"), "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw new DownloadError("manifest", `binaries.json could not be read (${(error as NodeJS.ErrnoException).code ?? "unknown error"})`);
  }
  return parseManifest(text);
}

/** The layout `s2-adbc` searches: the driver in `../lib/dbt` of the server's folder. */
export function managedPaths(storageDir: string, version: string): ManagedPaths {
  const root = path.join(storageDir, "runtime", `v${version}`);
  return {
    root,
    server: path.join(root, "bin", "dbt-s2"),
    driver: path.join(root, "lib", "dbt", DRIVER_FILE),
    licenses: path.join(root, "lib", "dbt", "LICENSES.txt"),
  };
}

/** https anywhere; http only to this computer, for tests and local mirrors. */
export function isAllowedUrl(url: URL): boolean {
  return url.protocol === "https:" || (url.protocol === "http:" && LOCAL_HOSTS.has(url.hostname));
}

/** A redirect may go to any allowed address except from https to a plain http one: an https mirror cannot send the request to a local port. */
export function isAllowedRedirect(from: URL, to: URL): boolean {
  return isAllowedUrl(to) && !(from.protocol === "https:" && to.protocol !== "https:");
}

/** The gzip of a file is no longer than its length twice, with some room for the header: what follows is not part of the file. */
export function maxGzipBytes(size: number): number {
  return size * 2 + 64 * 1024;
}

const DISK_CALLS = new Set(["open", "write", "mkdir", "rename", "chmod", "close", "fsync", "unlink", "rmdir"]);

function errorCode(error: unknown): string | undefined {
  const e = error as { code?: unknown; errors?: unknown[] };
  if (typeof e?.code === "string") return e.code;
  return Array.isArray(e?.errors) ? errorCode(e.errors[0]) : undefined;
}

function classify(error: unknown, signal: AbortSignal, file: string, host: string): DownloadError {
  if (error instanceof DownloadError) return error;
  if (signal.aborted) return new DownloadError("cancelled", "the download was cancelled", { file, host });
  const code = errorCode(error);
  if (code?.startsWith("Z_")) return new DownloadError("corrupt", `${file} is not valid gzip data (${code})`, { file, host, code });
  const syscall = (error as NodeJS.ErrnoException)?.syscall;
  if (syscall && DISK_CALLS.has(syscall)) return new DownloadError("disk", `${file} could not be written (${code ?? syscall})`, { file, host, code });
  return new DownloadError("network", `${host} could not be reached for ${file} (${code ?? String(error)})`, { file, host, code });
}

/** The response of a GET that answered 200, after at most five redirects. */
function open(url: URL, signal: AbortSignal, file: string, idleMs: number, redirects = 0): Promise<{ res: http.IncomingMessage; url: URL }> {
  return new Promise((resolve, reject) => {
    if (!isAllowedUrl(url)) {
      reject(new DownloadError("refused", `${url.protocol}//${url.host} is not allowed: downloads need https`, { file, host: url.host }));
      return;
    }
    const get = url.protocol === "https:" ? https.get : http.get;
    let answer: http.IncomingMessage | undefined;
    const request = get(url, { signal, timeout: idleMs, headers: { "user-agent": "dbt-s2", accept: "application/octet-stream" } }, (res) => {
      answer = res;
      const status = res.statusCode ?? 0;
      const location = res.headers.location;
      if ([301, 302, 303, 307, 308].includes(status) && location) {
        res.resume();
        if (redirects >= MAX_REDIRECTS) {
          reject(new DownloadError("redirects", `too many redirects for ${file}`, { file, host: url.host }));
          return;
        }
        let next: URL;
        try {
          next = new URL(location, url);
        } catch {
          reject(new DownloadError("refused", `a redirect to ${location} is not an address`, { file, host: url.host }));
          return;
        }
        if (!isAllowedRedirect(url, next)) {
          reject(new DownloadError("refused", `a redirect to ${next.protocol}//${next.host} is not allowed: downloads need https`, { file, host: next.host }));
          return;
        }
        open(next, signal, file, idleMs, redirects + 1).then(resolve, reject);
        return;
      }
      if (status !== 200) {
        res.resume();
        reject(new DownloadError("http", `${url.host} answered ${status} for ${file}`, { file, host: url.host, status }));
        return;
      }
      resolve({ res, url });
    });
    request.on("timeout", () => {
      const stalled = Object.assign(new Error("no data arrived"), { code: "ETIMEDOUT" });
      // Once the answer has begun, the body's stream is the one that reports it.
      (answer ?? request).destroy(stalled);
    });
    request.on("error", (error) => reject(classify(error, signal, file, url.host)));
  });
}

interface Job {
  promise: Promise<string>;
  controller: AbortController;
  waiters: number;
}

export interface BinaryManagerOptions {
  storageDir: string;
  manifest: Manifest;
  /** A key of `manifest.targets`, such as `linux-x64`. */
  target: string;
  /** Where releases are fetched from instead of the list's `baseUrl`; empty means the list's. */
  baseUrl?: () => string | undefined;
  onProgress?: (progress: Progress) => void;
  /** Gives up when no data arrives for this long; 30 seconds by default. */
  idleTimeoutMs?: number;
}

export class BinaryManager {
  readonly paths: ManagedPaths;
  private readonly assets: TargetAssets;
  private readonly jobs = new Map<Part, Job>();

  constructor(private readonly options: BinaryManagerOptions) {
    const assets = options.manifest.targets[options.target];
    if (!assets) throw new DownloadError("manifest", `binaries.json has nothing for ${options.target}`);
    this.assets = assets;
    this.paths = managedPaths(options.storageDir, options.manifest.version);
  }

  private hasFile(file: string, asset: Asset, executable: boolean): boolean {
    try {
      const stat = fs.statSync(file);
      return stat.isFile() && stat.size === asset.size && (!executable || (stat.mode & 0o111) !== 0);
    } catch {
      return false;
    }
  }

  /** Downloaded and, by its length, whole. */
  has(part: Part): boolean {
    return part === "server"
      ? this.hasFile(this.paths.server, this.assets.server, true)
      : this.hasFile(this.paths.driver, this.assets.driver, false) && this.hasFile(this.paths.licenses, this.assets.driverLicenses, false);
  }

  /**
   * The path of the part, downloaded first when it is not there. Calls that overlap share one
   * download, which stops when every one of them has cancelled.
   */
  ensure(part: Part, signal?: AbortSignal): Promise<string> {
    if (signal?.aborted) return Promise.reject(new DownloadError("cancelled", "the download was cancelled"));
    let shared = this.jobs.get(part);
    if (!shared) {
      const controller = new AbortController();
      const created: Job = {
        controller,
        waiters: 0,
        promise: this.run(part, controller.signal).finally(() => {
          if (this.jobs.get(part) === created) this.jobs.delete(part);
        }),
      };
      this.jobs.set(part, created);
      shared = created;
    }
    const job = shared;
    job.waiters++;
    return new Promise((resolve, reject) => {
      const cancel = () => {
        if (--job.waiters > 0) {
          reject(new DownloadError("cancelled", "the download was cancelled"));
          return;
        }
        // The last one: the download ends, and this call with it, once its temporary file is gone.
        if (this.jobs.get(part) === job) this.jobs.delete(part);
        job.controller.abort();
      };
      signal?.addEventListener("abort", cancel, { once: true });
      job.promise.then(
        (file) => {
          signal?.removeEventListener("abort", cancel);
          resolve(file);
        },
        (error) => {
          signal?.removeEventListener("abort", cancel);
          reject(error);
        },
      );
    });
  }

  private async run(part: Part, signal: AbortSignal): Promise<string> {
    const { server, driver, licenses } = this.paths;
    if (part === "server") {
      if (!this.has("server")) await this.fetch(this.assets.server, server, 0o755, part, signal);
    } else {
      if (!this.hasFile(licenses, this.assets.driverLicenses, false)) await this.fetch(this.assets.driverLicenses, licenses, 0o644, undefined, signal);
      if (!this.hasFile(driver, this.assets.driver, false)) await this.fetch(this.assets.driver, driver, 0o644, part, signal);
    }
    try {
      this.prune();
    } catch {
      // Tidying up never fails a download.
    }
    return part === "server" ? server : driver;
  }

  private urlFor(file: string): URL {
    const base = (this.options.baseUrl?.()?.trim() || this.options.manifest.baseUrl).replace(/\/+$/, "");
    try {
      return new URL(`${base}/v${this.options.manifest.version}/${file}`);
    } catch {
      throw new DownloadError("refused", `${base} is not an address`, { file });
    }
  }

  /** The gzip at the release address, checked, unzipped to a temporary file and renamed into place. */
  private async fetch(asset: Asset, dest: string, fileMode: number, report: Part | undefined, signal: AbortSignal): Promise<void> {
    const temp = `${dest}.part-${process.pid}-${crypto.randomBytes(4).toString("hex")}`;
    let host = "";
    let out: fs.WriteStream | undefined;
    try {
      const url = this.urlFor(asset.file);
      host = url.host;
      const opened = await open(url, signal, asset.file, this.options.idleTimeoutMs ?? IDLE_TIMEOUT_MS);
      host = opened.url.host;
      const length = Number(opened.res.headers["content-length"]);
      const total = Number.isFinite(length) && length > 0 ? length : undefined;
      const gzHash = crypto.createHash("sha256");
      const hash = crypto.createHash("sha256");
      let received = 0;
      let written = 0;
      const counting = new Transform({
        transform: (chunk: Buffer, _encoding, done) => {
          gzHash.update(chunk);
          received += chunk.length;
          if (received > maxGzipBytes(asset.size)) {
            done(new DownloadError("size", `${asset.file} is longer than the ${asset.size} bytes it should be`, { file: asset.file, host }));
            return;
          }
          if (report) this.options.onProgress?.({ part: report, received, total });
          done(null, chunk);
        },
      });
      const checking = new Transform({
        transform: (chunk: Buffer, _encoding, done) => {
          written += chunk.length;
          if (written > asset.size) {
            done(new DownloadError("size", `${asset.file} is longer than the ${asset.size} bytes it should be`, { file: asset.file, host }));
            return;
          }
          hash.update(chunk);
          done(null, chunk);
        },
      });
      fs.mkdirSync(path.dirname(dest), { recursive: true });
      out = fs.createWriteStream(temp, { mode: 0o600 });
      await pipeline(opened.res, counting, zlib.createGunzip(), checking, out, { signal });
      if (gzHash.digest("hex") !== asset.sha256Gz || (written === asset.size && hash.digest("hex") !== asset.sha256)) {
        throw new DownloadError("checksum", `${asset.file} does not match its checksum`, { file: asset.file, host });
      }
      if (written !== asset.size) {
        throw new DownloadError("size", `${asset.file} is ${written} bytes, not ${asset.size}`, { file: asset.file, host });
      }
      fs.chmodSync(temp, fileMode);
      fs.renameSync(temp, dest);
    } catch (error) {
      // The file may still be opening when the pipeline fails: wait for it to close before removing it.
      const writing = out;
      if (writing && !writing.closed) await new Promise<void>((resolve) => writing.destroy().once("close", resolve));
      try {
        fs.rmSync(temp, { force: true });
      } catch {
        // The folder is not there: nothing to remove.
      }
      throw classify(error, signal, asset.file, host);
    }
  }

  /** Other versions' folders, and temporary files that a download left long ago. */
  prune(): void {
    const runtime = path.dirname(this.paths.root);
    const current = path.basename(this.paths.root);
    if (!fs.existsSync(runtime)) return;
    for (const entry of fs.readdirSync(runtime, { withFileTypes: true })) {
      if (entry.isDirectory() && /^v\d/.test(entry.name) && entry.name !== current) {
        fs.rmSync(path.join(runtime, entry.name), { recursive: true, force: true });
      }
    }
    for (const dir of [path.dirname(this.paths.server), path.dirname(this.paths.driver)]) {
      if (!fs.existsSync(dir)) continue;
      for (const name of fs.readdirSync(dir)) {
        const file = path.join(dir, name);
        if (name.includes(".part-") && Date.now() - fs.statSync(file).mtimeMs > STALE_TEMP_MS) fs.rmSync(file, { force: true });
      }
    }
  }
}
