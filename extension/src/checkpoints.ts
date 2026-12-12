// Checkpoints of the working tree for the Modified tab, and what changed since one.
//
// A checkpoint is a commit of a snapshot of the working tree (untracked files that are not ignored
// too), kept under a hidden ref. The snapshot is built in a copy of the index, so the branch, the real
// index, the stash and the working tree are never touched. No `vscode` import: git is a port, and
// the tests run it against a repository of their own.

import { execFile } from "node:child_process";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import type { ChangedFile } from "./generated/ChangedFile";
import { joinChanges, parseHunks, parseNameStatus, relativeToProject } from "./gitText";

export const CHECKPOINT_REFS = "refs/dbt-s2/checkpoints";

/** The refs tried for the merge-base, in this order, when the setting is empty. */
export const BASE_REF_CANDIDATES = ["origin/HEAD", "origin/main", "origin/master", "main", "master"] as const;

export interface GitResult {
  code: number;
  stdout: string;
  stderr: string;
}

export interface GitRun {
  cwd: string;
  env?: Record<string, string>;
}

/** Runs `git`; a command that fails is a result with a code, not an error. */
export interface GitPort {
  run(args: string[], options: GitRun): Promise<GitResult>;
}

/** The most one git command may print, and how long it may run: a huge diff or a stuck filter ends as a failure, not as a hang. */
const MAX_OUTPUT_BYTES = 64 * 1024 * 1024;
const GIT_TIMEOUT_MS = 5 * 60 * 1000;

/** `git` through `execFile`: no shell, so no quoting of a path. */
export const execGit: GitPort = {
  run: (args, { cwd, env }) =>
    new Promise((resolve, reject) => {
      const options = { cwd, env: { ...process.env, ...env }, maxBuffer: MAX_OUTPUT_BYTES, timeout: GIT_TIMEOUT_MS, encoding: "utf8" as const };
      execFile("git", args, options, (error, stdout, stderr) => {
        if (error && (error as NodeJS.ErrnoException).code === "ENOENT") return reject(new GitMissing());
        const code = error ? (typeof error.code === "number" ? error.code : 1) : 0;
        resolve({ code, stdout, stderr: stderr || (error && typeof error.code !== "number" ? error.message : "") });
      });
    }),
};

export class GitMissing extends Error {
  constructor() {
    super("git is not installed, or not on the PATH.");
  }
}

/** The git command of an argument list, after `-c name=value` pairs and other options. */
export function gitCommandOf(args: string[]): string {
  for (let at = 0; at < args.length; at++) {
    if (args[at] === "-c") at++;
    else if (!args[at].startsWith("-")) return args[at];
  }
  return args[0] ?? "";
}

export class GitFailed extends Error {
  constructor(args: string[], result: GitResult) {
    super(`git ${gitCommandOf(args)} failed: ${result.stderr.trim() || `exit ${result.code}`}`);
  }
}

/** Where a project is in its repository. */
export interface Repo {
  /** The project folder: git runs here. */
  dir: string;
  /** The top of the working tree. */
  top: string;
  /** The project's place in it, `dbt/` or empty. */
  prefix: string;
  /** The repository's own folder: `.git`, or the worktree's. */
  gitDir: string;
}

export interface Checkpoint {
  /** The full ref name. */
  ref: string;
  /** The commit. */
  commit: string;
  /** Epoch milliseconds, from the ref's name. */
  createdAt: number;
}

export type Base = { kind: "found"; ref: string; mergeBase: string } | { kind: "none"; tried: string[] };

/** The identity of a checkpoint's commit: a repository without a user still gets checkpoints. */
const IDENTITY = {
  GIT_AUTHOR_NAME: "dbt S2",
  GIT_AUTHOR_EMAIL: "dbt-s2@localhost",
  GIT_COMMITTER_NAME: "dbt S2",
  GIT_COMMITTER_EMAIL: "dbt-s2@localhost",
};

// `--no-relative`: a user's `diff.relative=true` would print paths from the project folder, and the project's prefix would be cut twice.
const NO_PREFIXES = ["-c", "core.quotePath=false", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-relative", "--src-prefix=a/", "--dst-prefix=b/"];

/** How many times a checkpoint that lost the race for its name tries the next one. */
const NAME_TRIES = 5;

export class Checkpoints {
  constructor(private readonly git: GitPort) {}

  private async ask(args: string[], repo: { dir: string }, env?: Record<string, string>): Promise<string> {
    const result = await this.git.run(args, { cwd: repo.dir, env });
    if (result.code !== 0) throw new GitFailed(args, result);
    return result.stdout;
  }

  /** `undefined` when the folder is in no repository; any other failure (`dubious ownership`, a corrupt repository) is thrown. */
  async locate(dir: string): Promise<Repo | undefined> {
    const args = ["rev-parse", "--show-toplevel", "--show-prefix", "--absolute-git-dir"];
    // Messages in English, so that "not a git repository" is recognised whatever the user's language.
    const result = await this.git.run(args, { cwd: dir, env: { LC_ALL: "C", LANGUAGE: "C" } });
    if (result.code !== 0) {
      if (result.code === 128 && /not a git repository/i.test(result.stderr)) return undefined;
      throw new GitFailed(args, result);
    }
    const [top, prefix, gitDir] = result.stdout.split("\n");
    return { dir, top, prefix, gitDir };
  }

  /** Newest first. */
  async list(repo: Repo): Promise<Checkpoint[]> {
    const out = await this.ask(["for-each-ref", "--format=%(refname)%00%(objectname)", CHECKPOINT_REFS], repo);
    return out
      .split("\n")
      .filter((line) => line !== "")
      .map((line) => {
        const [ref, commit] = line.split("\0");
        return { ref, commit, createdAt: Number(ref.slice(CHECKPOINT_REFS.length + 1)) };
      })
      .sort((a, b) => b.createdAt - a.createdAt);
  }

  /**
   * A checkpoint of the working tree as it is now. The ref is made with no old value: when another
   * window or a second click took the name first, the next one is tried.
   */
  async create(repo: Repo, now: () => number = Date.now): Promise<Checkpoint> {
    const tree = await this.withSnapshot(repo, false, async (tree) => tree);
    const head = await this.git.run(["rev-parse", "--verify", "-q", "HEAD"], { cwd: repo.dir });
    const parents = head.code === 0 ? ["-p", head.stdout.trim()] : [];
    const commit = (
      await this.ask(["-c", "commit.gpgsign=false", "commit-tree", tree, ...parents, "-m", "dbt S2 checkpoint"], repo, IDENTITY)
    ).trim();
    for (let attempt = 1; ; attempt++) {
      const newest = (await this.list(repo))[0];
      const createdAt = Math.max(now(), (newest?.createdAt ?? 0) + 1);
      const ref = `${CHECKPOINT_REFS}/${createdAt}`;
      const args = ["update-ref", ref, commit, ""];
      const made = await this.git.run(args, { cwd: repo.dir });
      if (made.code === 0) return { ref, commit, createdAt };
      if (attempt >= NAME_TRIES) throw new GitFailed(args, made);
    }
  }

  async delete(repo: Repo, checkpoint: Checkpoint): Promise<void> {
    await this.ask(["update-ref", "-d", checkpoint.ref], repo);
  }

  /** The first ref that resolves, and its merge-base with HEAD. `setting` names the only one to try. */
  async resolveBase(repo: Repo, setting: string): Promise<Base> {
    const candidates = setting.trim() !== "" ? [setting.trim()] : [...BASE_REF_CANDIDATES];
    for (const ref of candidates) {
      const found = await this.git.run(["rev-parse", "--verify", "-q", `${ref}^{commit}`], { cwd: repo.dir });
      if (found.code !== 0) continue;
      const base = await this.git.run(["merge-base", ref, "HEAD"], { cwd: repo.dir });
      if (base.code === 0) return { kind: "found", ref, mergeBase: base.stdout.trim() };
    }
    return { kind: "none", tried: candidates };
  }

  /**
   * The files that differ between `since` (a checkpoint's commit, or the merge-base) and the working
   * tree now, project-relative. The working tree is snapshotted the same way, without a ref, and its
   * objects go to a folder of their own, so the repository's object database is not written to.
   */
  async changedSince(repo: Repo, since: string): Promise<ChangedFile[]> {
    return this.withSnapshot(repo, true, async (now, env) => {
      const trees = [`${since}^{tree}`, now];
      const names = await this.ask([...NO_PREFIXES, "--name-status", "-z", "-M", ...trees], repo, env);
      const diff = await this.ask([...NO_PREFIXES, "-U0", "-M", ...trees], repo, env);
      return relativeToProject(joinChanges(parseNameStatus(names), parseHunks(diff)), repo.prefix);
    });
  }

  /**
   * Hands `use` the tree of the working tree (untracked files in, ignored files out), built in a copy
   * of the index, and the environment git needs to read it. With `quarantine` the objects it writes
   * are kept in a temporary folder, and the repository's own are only read.
   */
  private async withSnapshot<T>(repo: Repo, quarantine: boolean, use: (tree: string, env: Record<string, string>) => Promise<T>): Promise<T> {
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-index-"));
    try {
      const places = (await this.ask(["rev-parse", "--git-path", "index", "--git-path", "objects"], repo)).split("\n");
      const real = path.resolve(repo.dir, places[0].trim());
      const copy = path.join(folder, "index");
      if (fs.existsSync(real)) {
        // The copy keeps the index's own time (a millisecond less, so that rounding never makes it newer): git rehashes
        // an entry that is as new as the index, as it may have changed after it was written, and a newer copy would
        // make it trust a stale entry.
        const stat = fs.statSync(real);
        fs.copyFileSync(real, copy);
        fs.utimesSync(copy, stat.atimeMs / 1000, (stat.mtimeMs - 1) / 1000);
      }
      const env: Record<string, string> = { GIT_INDEX_FILE: copy };
      if (quarantine) {
        const objects = path.join(folder, "objects");
        fs.mkdirSync(objects);
        env.GIT_OBJECT_DIRECTORY = objects;
        env.GIT_ALTERNATE_OBJECT_DIRECTORIES = path.resolve(repo.dir, places[1].trim());
      }
      const top = { dir: repo.top };
      // `--ignore-errors` indexes what it can: a file that cannot be read, or a nested repository without a
      // commit, makes `add` exit 1, and must not stop the snapshot of everything else.
      const added = await this.git.run(["add", "-A", "--ignore-errors"], { cwd: top.dir, env });
      if (added.code !== 0 && added.code !== 1) throw new GitFailed(["add", "-A", "--ignore-errors"], added);
      const tree = (await this.ask(["write-tree"], top, env)).trim();
      return await use(tree, env);
    } finally {
      fs.rmSync(folder, { recursive: true, force: true });
    }
  }
}
