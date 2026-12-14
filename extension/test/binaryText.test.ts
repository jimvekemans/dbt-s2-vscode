import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { DownloadError, type FailureKind } from "../src/binaryManager";
import {
  DOWNLOAD_COMMAND,
  UNSUPPORTED_STATUS,
  downloadPercent,
  downloadingStatus,
  driverDownloadProblem,
  machineProblem,
  serverDownloadProblem,
} from "../src/binaryText";

test("the command is named as the Command Palette shows it", () => {
  assert.equal(DOWNLOAD_COMMAND, "dbt S2: Download Server and SingleStore Driver");
});

test("progress is a whole percent, never 100 before the file is whole, and absent without a length", () => {
  assert.equal(downloadPercent(0, 1000), 0);
  assert.equal(downloadPercent(425, 1000), 42);
  assert.equal(downloadPercent(1000, 1000), 99);
  assert.equal(downloadPercent(5, undefined), undefined);
  assert.equal(downloadPercent(5, 0), undefined);
  assert.equal(downloadingStatus(undefined), "$(cloud-download) dbt S2 · downloading server");
  assert.equal(downloadingStatus(42), "$(cloud-download) dbt S2 · downloading server · 42%");
});

const error = (kind: FailureKind, detail: DownloadError["detail"] = {}) => new DownloadError(kind, "internal wording", detail);
const MIRROR = " dbtS2.server.downloadBaseUrl can point to a mirror of the release files.";

test("a failed download says what went wrong and what to do, in plain words", () => {
  const cases: [DownloadError, string, string][] = [
    [error("network", { host: "github.com", code: "ENOTFOUND" }), "github.com could not be reached (ENOTFOUND)", MIRROR],
    [error("network", { host: "github.com" }), "github.com could not be reached", MIRROR],
    [error("http", { host: "github.com", status: 404, file: "dbt-s2-linux-x64.gz" }), "github.com answered 404 for dbt-s2-linux-x64.gz", MIRROR],
    [error("refused", { host: "example.com" }), "example.com is not an https address", MIRROR],
    [error("refused"), "the download address is not an https address", MIRROR],
    [error("redirects", { host: "github.com" }), "github.com redirected too many times", MIRROR],
    [error("checksum", { file: "dbt-s2-linux-x64.gz" }), "dbt-s2-linux-x64.gz arrived damaged: its checksum does not match", ""],
    [error("size", { file: "dbt-s2-linux-x64.gz" }), "dbt-s2-linux-x64.gz arrived with the wrong length", ""],
    [error("corrupt", { file: "dbt-s2-linux-x64.gz" }), "dbt-s2-linux-x64.gz arrived damaged: it cannot be unzipped", ""],
    [error("disk", { file: "dbt-s2-linux-x64.gz", code: "ENOSPC" }), "dbt-s2-linux-x64.gz could not be saved (ENOSPC)", ""],
    [error("manifest"), "the list of downloads that came with the extension is damaged", ""],
    [error("cancelled"), "the download was cancelled", ""],
  ];
  for (const [failure, reason, hint] of cases) {
    assert.equal(
      serverDownloadProblem(failure),
      `dbt S2 could not download its server: ${reason}. Run dbt S2: Download Server and SingleStore Driver to try again, or set dbtS2.server.path to a copy you have.${hint}`,
    );
    assert.equal(
      driverDownloadProblem(failure),
      `dbt S2 could not download the SingleStore driver: ${reason}. Try again, or set dbtS2.live.driverPath to a copy you have.${hint}`,
    );
  }
});

test("what a user reads about a download never uses the internal words", () => {
  for (const kind of ["network", "http", "refused", "redirects", "checksum", "size", "corrupt", "disk", "cancelled", "manifest"] as const) {
    const text = `${serverDownloadProblem(error(kind))} ${driverDownloadProblem(error(kind))} ${downloadingStatus(10)}`;
    assert.doesNotMatch(text, /\b(ADBC|Arrow|sidecar|snapshot|gzip|sha-?256|manifest|binaries\.json)\b/i, kind);
  }
});

test("the extension declares the command and the two settings", () => {
  // Runs as out/test/binaryText.test.mjs.
  const manifest = JSON.parse(fs.readFileSync(fileURLToPath(new URL("../../package.json", import.meta.url)), "utf8"));
  const command = manifest.contributes.commands.find((c: { command: string }) => c.command === "dbtS2.downloadBinaries");
  assert.equal(`${command.category}: ${command.title}`, DOWNLOAD_COMMAND);
  const properties = manifest.contributes.configuration.properties;
  assert.equal(properties["dbtS2.server.autoDownload"].default, true);
  assert.equal(properties["dbtS2.server.downloadBaseUrl"].default, "");
  for (const key of ["dbtS2.server.autoDownload", "dbtS2.server.downloadBaseUrl"]) {
    assert.equal(properties[key].scope, "machine", `${key}: a workspace must not choose where code is fetched from`);
  }
  assert.match(properties["dbtS2.server.path"].markdownDescription, /downloaded/);
  assert.match(properties["dbtS2.live.driverPath"].markdownDescription, /downloaded/);
});

test("Linux on x86-64 with glibc 2.34 or newer is where the server runs: nothing is said", () => {
  for (const glibc of ["2.34", "2.36", "2.39", "3.0", "2.34.1", "unknown"]) {
    assert.equal(machineProblem({ os: "linux", arch: "x64", glibc, musl: false }), undefined, glibc);
  }
});

test("a window on Windows or macOS is told to open the folder on the Linux side", () => {
  assert.equal(
    machineProblem({ os: "win32", arch: "x64", glibc: undefined, musl: false }),
    "dbt S2 runs on Linux on x86-64, and this window runs on Windows (x64). Open the folder in WSL, a dev container or over SSH, and dbt S2 runs on the Linux side, or set dbtS2.server.path to a dbt-s2 built for this machine.",
  );
  assert.equal(
    machineProblem({ os: "darwin", arch: "arm64", glibc: undefined, musl: false }),
    "dbt S2 runs on Linux on x86-64, and this window runs on macOS (arm64). Open the folder in WSL, a dev container or over SSH, and dbt S2 runs on the Linux side, or set dbtS2.server.path to a dbt-s2 built for this machine.",
  );
  assert.match(machineProblem({ os: "freebsd", arch: "x64", glibc: undefined, musl: false }) ?? "", /runs on freebsd \(x64\)/);
});

test("Linux that is not x86-64, musl and an old glibc each say what they are", () => {
  assert.equal(
    machineProblem({ os: "linux", arch: "arm64", glibc: "2.36", musl: false }),
    "dbt S2 runs on Linux on x86-64, and this machine is Linux on arm64. Use a machine or container on x86-64, or set dbtS2.server.path to a dbt-s2 built for this machine.",
  );
  assert.equal(
    machineProblem({ os: "linux", arch: "x64", glibc: undefined, musl: true }),
    "The dbt S2 server needs glibc 2.34 or newer, and this Linux has none (musl, as on Alpine). Use a container based on Debian, Ubuntu or RHEL, or set dbtS2.server.path to a dbt-s2 built for this machine.",
  );
  assert.equal(
    machineProblem({ os: "linux", arch: "x64", glibc: "2.31", musl: false }),
    "The dbt S2 server needs glibc 2.34 or newer, and this Linux has glibc 2.31. Use Debian 12, Ubuntu 22.04, RHEL 9 or newer, or set dbtS2.server.path to a dbt-s2 built for this machine.",
  );
  assert.match(machineProblem({ os: "linux", arch: "x64", glibc: "1.99", musl: false }) ?? "", /glibc 1\.99/);
  assert.equal(UNSUPPORTED_STATUS, "$(error) dbt S2 · needs Linux x86-64");
});

test("a Linux whose glibc is not named, and that has no musl loader, is taken as one the server runs on", () => {
  // VS Code's server runtime can leave glibcVersionRuntime out of its report on a glibc 2.39 dev container.
  assert.equal(machineProblem({ os: "linux", arch: "x64", glibc: undefined, musl: false }), undefined);
});
