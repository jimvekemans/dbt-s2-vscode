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
