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
    const found = local[name] ?? base[name];
    return found !== undefined && found !== "" ? found : (fallback ?? "");
  });
}

export interface EnvLayers {
  process: NodeJS.ProcessEnv | Env;
  /** Parsed env files, in reading order; later files win. */
  files: Env[];
  /** The `dbtS2.env` setting. */
  settings: Env;
}

/** Shell, then env files, then settings; the experimental-adapter switch always last. */
export function assembleEnv(layers: EnvLayers): Env {
  const env: Env = {};
  for (const [key, value] of Object.entries(layers.process)) {
    if (typeof value === "string") env[key] = value;
  }
  for (const file of layers.files) Object.assign(env, file);
  for (const [key, value] of Object.entries(layers.settings)) {
    if (typeof value === "string") env[key] = value;
  }
  env.DBT_ALLOW_EXPERIMENTAL_ADAPTERS = "true";
  return env;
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
