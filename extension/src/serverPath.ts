// Which `dbt-s2` binary to start.

export type ServerChoice =
  | { ok: true; path: string; from: "setting" | "bundled" | "path" }
  | { ok: false; problem: string };

export interface ServerPathInputs {
  setting: string | undefined;
  extensionDir: string;
  workspaceDir: string;
  home: string;
  /** The PATH of the environment the server will run in. */
  pathVar: string | undefined;
  isExecutable: (path: string) => boolean;
}

export function expandPath(raw: string, workspaceDir: string, home: string): string {
  let path = raw.trim().replace(/\$\{workspaceFolder\}/g, workspaceDir);
  if (path === "~" || path.startsWith("~/")) path = home + path.slice(1);
  if (!path.startsWith("/")) path = `${workspaceDir.replace(/\/+$/, "")}/${path}`;
  return path;
}

/** The setting, else the binary bundled in the extension, else `dbt-s2` on PATH. */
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
  for (const dir of (inputs.pathVar ?? "").split(":")) {
    if (dir === "") continue;
    const candidate = `${dir.replace(/\/+$/, "")}/dbt-s2`;
    if (inputs.isExecutable(candidate)) return { ok: true, path: candidate, from: "path" };
  }
  return {
    ok: false,
    problem: "The dbt S2 server (dbt-s2) was not found: it is not bundled with this extension and not on PATH. Set dbtS2.server.path to its location.",
  };
}
