// The server's environment: the fork reads env_var() from the process environment.

export type Env = Record<string, string>;

/** Parses a `.env` file. Later lines win; `${NAME}` expands from earlier lines, then `base`. */
export function parseDotEnv(text: string, base: Env = {}): Env {
  const out: Env = {};
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  for (let i = 0; i < lines.length; i++) {
    let line = lines[i].trim();
    if (line === "" || line.startsWith("#")) continue;
    if (line.startsWith("export ")) line = line.slice(7).trimStart();
    const eq = line.indexOf("=");
    if (eq <= 0) continue;
    const key = line.slice(0, eq).trim();
    if (!/^[A-Za-z_][A-Za-z0-9_.]*$/.test(key)) continue;
    let rest = line.slice(eq + 1).trimStart();
    const quote = rest[0];
    let value: string;
    if (quote === '"' || quote === "'" || quote === "`") {
      // A quoted value may span lines until its closing quote.
      let body = rest.slice(1);
      let close = findClose(body, quote);
      while (close < 0 && i + 1 < lines.length) {
        body += "\n" + lines[++i];
        close = findClose(body, quote);
      }
      value = close < 0 ? body : body.slice(0, close);
      if (quote === '"') {
        value = value.replace(/\\([nrt"\\$])|(\$\{[^}]*\})/g, (_, esc: string | undefined, ref: string | undefined) =>
          ref !== undefined ? expand(ref, out, base) : esc === "n" ? "\n" : esc === "r" ? "\r" : esc === "t" ? "\t" : esc!,
        );
      }
    } else {
      const hash = rest.search(/\s#/);
      value = (hash >= 0 ? rest.slice(0, hash) : rest).trim();
      value = expand(value, out, base);
    }
    out[key] = value;
  }
  return out;
}

function findClose(body: string, quote: string): number {
  for (let i = 0; i < body.length; i++) {
    if (body[i] === "\\" && quote === '"') {
      i++;
      continue;
    }
    if (body[i] === quote) return i;
  }
  return -1;
}

function expand(value: string, local: Env, base: Env): string {
  return value.replace(/\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}/g, (_, name: string, fallback?: string) => {
    const found = (isShellOnly(name) ? undefined : local[name]) ?? base[name];
    return found !== undefined && found !== "" ? found : (fallback ?? "");
  });
}

/** `PATH` and `LD_*` choose which program runs and what it loads: only the shell sets them. */
export function isShellOnly(name: string): boolean {
  return name === "PATH" || name.startsWith("LD_");
}

/** The variables a file or the settings may set, and the names left out. */
export function withoutShellOnly(vars: Env): { kept: Env; ignored: string[] } {
  const kept: Env = {};
  const ignored: string[] = [];
  for (const [name, value] of Object.entries(vars)) {
    if (isShellOnly(name)) ignored.push(name);
    else kept[name] = value;
  }
  return { kept, ignored };
}

/** What the output channel says of names left out of `source` (a file, or a setting). */
export function ignoredNote(names: string[], source: string): string {
  return `ignored ${names.join(", ")} in ${source}: only your shell sets PATH and names that start with LD_`;
}

export interface EnvFileRead {
  file: string;
  /** What the file sets, without the names only the shell sets. */
  vars: Env;
  /** The names it set and that were left out. */
  ignored: string[];
}

/** The files in reading order; a file's `${NAME}` sees the shell and the files before it. */
export function readEnvFiles(files: { file: string; text: string }[], shell: Env): EnvFileRead[] {
  let soFar: Env = { ...shell };
  return files.map(({ file, text }) => {
    const { kept, ignored } = withoutShellOnly(parseDotEnv(text, soFar));
    soFar = { ...soFar, ...kept };
    return { file, vars: kept, ignored };
  });
}

/** The switch `assembleEnv` always sets itself. */
const EXPERIMENTAL_ADAPTERS = "DBT_ALLOW_EXPERIMENTAL_ADAPTERS";

export interface EnvLayers {
  process: NodeJS.ProcessEnv | Env;
  /** Parsed env files, in reading order; later files win. */
  files: Env[];
  /** The `dbtS2.env` setting. */
  settings: Env;
}

/** Shell, then env files, then settings, neither of which sets what only the shell sets; the experimental-adapter switch always last. */
export function assembleEnv(layers: EnvLayers): Env {
  const env: Env = {};
  for (const [key, value] of Object.entries(layers.process)) {
    if (typeof value === "string") env[key] = value;
  }
  for (const file of layers.files) Object.assign(env, withoutShellOnly(file).kept);
  for (const [key, value] of Object.entries(layers.settings)) {
    if (typeof value === "string" && !isShellOnly(key)) env[key] = value;
  }
  env[EXPERIMENTAL_ADAPTERS] = "true";
  return env;
}

/** The names the files and the settings gave the server, which `assembleEnv` took from them; never a value. */
export function appliedNames(layers: Pick<EnvLayers, "files" | "settings">): string[] {
  const names = new Set<string>();
  for (const file of layers.files) for (const name of Object.keys(withoutShellOnly(file).kept)) names.add(name);
  for (const [name, value] of Object.entries(layers.settings)) if (typeof value === "string" && !isShellOnly(name)) names.add(name);
  names.delete(EXPERIMENTAL_ADAPTERS);
  return [...names].sort();
}

/** Env files to read for a project, in reading order, without duplicates. */
export function envFileCandidates(workspaceDir: string, projectDir: string, extra: string | undefined): string[] {
  const join = (a: string, b: string) => (b.startsWith("/") ? b : `${a.replace(/\/+$/, "")}/${b}`);
  const dirs = workspaceDir === projectDir ? [workspaceDir] : [workspaceDir, projectDir];
  const files: string[] = [];
  for (const dir of dirs) files.push(join(dir, ".env"), join(dir, ".devcontainer/.env"));
  if (extra && extra.trim() !== "") files.push(join(workspaceDir, extra.trim()));
  return [...new Set(files)];
}
