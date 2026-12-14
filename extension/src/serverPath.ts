// Which `dbt-s2` binary to start, and which driver goes live with.

import { SERVER_NOT_DOWNLOADED, DRIVER_NOT_DOWNLOADED } from "./binaryText";

export type ServerChoice =
  | { ok: true; path: string; from: "setting" | "bundled" | "path" }
  /** `download`: not on disk yet; fetch it first. */
  | { ok: true; path: string; from: "managed"; download: boolean }
  /** `unsupported`: no build of the server runs on this machine. */
  | { ok: false; problem: string; unsupported?: boolean };

/** The copy the extension downloads, when its `binaries.json` has one for this platform. */
export interface Managed {
  path: string;
  autoDownload: boolean;
}

export interface ServerPathInputs {
  setting: string | undefined;
  extensionDir: string;
  workspaceDir: string;
  home: string;
  /** The PATH of the environment the server will run in. */
  pathVar: string | undefined;
  isExecutable: (path: string) => boolean;
  managed?: Managed;
  /** Why no build of the server runs on this machine; said when nothing else is found. */
  unsupported?: string;
}

export function expandPath(raw: string, workspaceDir: string, home: string): string {
  let path = raw.trim().replace(/\$\{workspaceFolder\}/g, workspaceDir);
  if (path === "~" || path.startsWith("~/")) path = home + path.slice(1);
  if (!path.startsWith("/")) path = `${workspaceDir.replace(/\/+$/, "")}/${path}`;
  return path;
}

/**
 * The setting, else the binary bundled in the extension, else the downloaded one, else `dbt-s2` on PATH; on a machine
 * no build runs on, what it is.
 */
export function chooseServerPath(inputs: ServerPathInputs): ServerChoice {
  const setting = inputs.setting?.trim();
  if (setting) {
    const path = expandPath(setting, inputs.workspaceDir, inputs.home);
    return inputs.isExecutable(path)
      ? { ok: true, path, from: "setting" }
      : { ok: false, problem: `The dbt S2 server set in dbtS2.server.path was not found or cannot run: ${path}` };
  }
  const bundled = `${inputs.extensionDir.replace(/\/+$/, "")}/server/bin/dbt-s2`;
  if (inputs.isExecutable(bundled)) return { ok: true, path: bundled, from: "bundled" };
  const { managed } = inputs;
  if (managed && inputs.isExecutable(managed.path)) return { ok: true, path: managed.path, from: "managed", download: false };
  if (managed?.autoDownload) return { ok: true, path: managed.path, from: "managed", download: true };
  for (const dir of (inputs.pathVar ?? "").split(":")) {
    if (dir === "") continue;
    const candidate = `${dir.replace(/\/+$/, "")}/dbt-s2`;
    if (inputs.isExecutable(candidate)) return { ok: true, path: candidate, from: "path" };
  }
  if (managed) return { ok: false, problem: SERVER_NOT_DOWNLOADED };
  if (inputs.unsupported) return { ok: false, problem: inputs.unsupported, unsupported: true };
  return {
    ok: false,
    problem: "The dbt S2 server (dbt-s2) was not found: it is not bundled with this extension and not on PATH. Set dbtS2.server.path to its location.",
  };
}

export interface DriverInputs {
  /** `dbtS2.live.driverPath`, expanded. */
  setting: string | undefined;
  /** The server that runs, when known. */
  serverPath: string | undefined;
  managed: Managed | undefined;
  isFile: (path: string) => boolean;
}

export type DriverChoice =
  /** The setting: the server says so itself when it is not a file. */
  | { kind: "given"; path: string }
  /** Beside the server: the server finds it itself. */
  | { kind: "found" }
  | { kind: "managed"; path: string; download: boolean }
  | { kind: "off"; problem: string }
  /** Nothing to offer; the server says what it tried. */
  | { kind: "none" };

export const DRIVER_FILE = "libadbc_driver_singlestore.so";

/** The places `s2-adbc` searches, in its order, then the downloaded copy. */
export function chooseDriver(inputs: DriverInputs): DriverChoice {
  const setting = inputs.setting?.trim();
  if (setting) return { kind: "given", path: setting };
  const beside = inputs.serverPath ? `${dirname(dirname(inputs.serverPath))}/lib/dbt/${DRIVER_FILE}` : undefined;
  if (beside && inputs.isFile(beside)) return { kind: "found" };
  const { managed } = inputs;
  if (!managed) return { kind: "none" };
  if (inputs.isFile(managed.path)) return { kind: "managed", path: managed.path, download: false };
  return managed.autoDownload ? { kind: "managed", path: managed.path, download: true } : { kind: "off", problem: DRIVER_NOT_DOWNLOADED };
}

function dirname(path: string): string {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}
