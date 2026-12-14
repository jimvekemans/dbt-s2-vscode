// What a user reads when dbt S2 downloads its server or the SingleStore driver.
// No `vscode` import: the tests run this under plain Node.

import type { DownloadError } from "./binaryManager";

/** As the Command Palette shows `dbtS2.downloadBinaries`. */
export const DOWNLOAD_COMMAND = "dbt S2: Download Server and SingleStore Driver";

export const SERVER_NOT_DOWNLOADED = `The dbt S2 server has not been downloaded, and automatic downloads are off. Run ${DOWNLOAD_COMMAND}, or set dbtS2.server.path.`;

export const DRIVER_NOT_DOWNLOADED = `Cannot go live: the SingleStore driver is not on this computer, and automatic downloads are off. Run ${DOWNLOAD_COMMAND}, or set dbtS2.live.driverPath.`;

export const NOTHING_TO_DOWNLOAD = "This copy of dbt S2 has no downloads to offer.";

export const DOWNLOADED = "The dbt S2 server and the SingleStore driver are ready.";

export const DOWNLOADING_TOOLTIP = "Downloading the dbt S2 server. This happens once after an install or an update.";

export const DRIVER_PROGRESS_TITLE = "dbt S2: downloading the SingleStore driver";

export const DOWNLOAD_PROGRESS_TITLE = "dbt S2: downloading the server and the SingleStore driver";

/**
 * The machine the extension runs on: `process.platform`, `process.arch`, the glibc of a Linux when it is known, and
 * whether its C library is musl (found by musl's own loader, not by a glibc that is not named).
 */
export interface Machine {
  os: string;
  arch: string;
  glibc: string | undefined;
  musl: boolean;
}

/** The status bar on a machine no build of the server runs on. */
export const UNSUPPORTED_STATUS = "$(error) dbt S2 · needs Linux x86-64";

/** The oldest glibc the server's build runs on. */
export const OLDEST_GLIBC = "2.34";

/** The server is built for Linux on x86-64 with glibc 2.34 or newer: says what this machine is when it is not that. */
export function machineProblem(machine: Machine): string | undefined {
  const { os, arch, glibc, musl } = machine;
  const elsewhere = "Open the folder in WSL, a dev container or over SSH, and dbt S2 runs on the Linux side";
  const own = "or set dbtS2.server.path to a dbt-s2 built for this machine";
  if (os === "win32" || os === "darwin") {
    const name = os === "win32" ? "Windows" : "macOS";
    return `dbt S2 runs on Linux on x86-64, and this window runs on ${name} (${arch}). ${elsewhere}, ${own}.`;
  }
  if (os !== "linux") return `dbt S2 runs on Linux on x86-64, and this window runs on ${os} (${arch}). ${elsewhere}, ${own}.`;
  if (arch !== "x64") return `dbt S2 runs on Linux on x86-64, and this machine is Linux on ${arch}. Use a machine or container on x86-64, ${own}.`;
  if (musl && glibc === undefined) {
    return `The dbt S2 server needs glibc ${OLDEST_GLIBC} or newer, and this Linux has none (musl, as on Alpine). Use a container based on Debian, Ubuntu or RHEL, ${own}.`;
  }
  // A glibc that is not known is taken as new enough: the server says so itself if it is not.
  if (glibc !== undefined && olderThan(glibc, OLDEST_GLIBC)) {
    return `The dbt S2 server needs glibc ${OLDEST_GLIBC} or newer, and this Linux has glibc ${glibc}. Use Debian 12, Ubuntu 22.04, RHEL 9 or newer, ${own}.`;
  }
  return undefined;
}

/** `2.31` is older than `2.34`; a version that is not numbers is taken as new enough. */
function olderThan(version: string, oldest: string): boolean {
  const parts = (text: string) => text.split(".").map((part) => Number.parseInt(part, 10));
  const [have, need] = [parts(version), parts(oldest)];
  if (have.some(Number.isNaN)) return false;
  for (let i = 0; i < need.length; i++) {
    const [a, b] = [have[i] ?? 0, need[i] ?? 0];
    if (a !== b) return a < b;
  }
  return false;
}

/** Whole percent of the download, held below 100 until the file is checked; unknown without a length. */
export function downloadPercent(received: number, total: number | undefined): number | undefined {
  if (total === undefined || total <= 0) return undefined;
  return Math.min(99, Math.floor((received / total) * 100));
}

export function downloadingStatus(percent: number | undefined): string {
  return `$(cloud-download) dbt S2 · downloading server${percent === undefined ? "" : ` · ${percent}%`}`;
}

function reason(error: DownloadError): string {
  const { host, file, status, code } = error.detail;
  switch (error.kind) {
    case "network":
      return `${host ?? "the download address"} could not be reached${code ? ` (${code})` : ""}`;
    case "http":
      return `${host ?? "the download address"} answered ${status} for ${file}`;
    case "refused":
      return `${host ?? "the download address"} is not an https address`;
    case "redirects":
      return `${host ?? "the download address"} redirected too many times`;
    case "checksum":
      return `${file} arrived damaged: its checksum does not match`;
    case "size":
      return `${file} arrived with the wrong length`;
    case "corrupt":
      return `${file} arrived damaged: it cannot be unzipped`;
    case "disk":
      return `${file} could not be saved${code ? ` (${code})` : ""}`;
    case "manifest":
      return "the list of downloads that came with the extension is damaged";
    case "cancelled":
      return "the download was cancelled";
  }
}

/** Only for failures a mirror can help with. */
function mirrorHint(error: DownloadError): string {
  return ["network", "http", "refused", "redirects"].includes(error.kind)
    ? " dbtS2.server.downloadBaseUrl can point to a mirror of the release files."
    : "";
}

export function serverDownloadProblem(error: DownloadError): string {
  return `dbt S2 could not download its server: ${reason(error)}. Run ${DOWNLOAD_COMMAND} to try again, or set dbtS2.server.path to a copy you have.${mirrorHint(error)}`;
}

export function driverDownloadProblem(error: DownloadError): string {
  return `dbt S2 could not download the SingleStore driver: ${reason(error)}. Try again, or set dbtS2.live.driverPath to a copy you have.${mirrorHint(error)}`;
}
