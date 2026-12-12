import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";
import { CHECKPOINT_REFS, Checkpoints, GitFailed, execGit, gitCommandOf, type Repo } from "../src/checkpoints";

// Runs as out/test/checkpoints.test.mjs, against a repository of its own under the temporary folder.

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" });

function write(dir: string, file: string, text: string): void {
  fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
  fs.writeFileSync(path.join(dir, file), text);
}

/** A repository with a project in `dbt/`: two committed models, one staged edit, one untracked file and an ignored one. */
async function prepare(): Promise<{ root: string; repo: Repo; checkpoints: Checkpoints }> {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-checkpoints-"));
  git(root, "init", "-q", "-b", "main");
  write(root, ".gitignore", "ignored/\n");
  write(root, "dbt/models/a.sql", "select 1\nselect 2\nselect 3\n");
  write(root, "dbt/models/b.sql", "select 1\n");
  write(root, "README.md", "readme\n");
  git(root, "add", "-A");
  git(root, "commit", "-q", "-m", "first");
  write(root, "dbt/models/b.sql", "select 1, 2\n");
  git(root, "add", "dbt/models/b.sql");
  write(root, "dbt/models/untracked.sql", "select 9\n");
  write(root, "dbt/ignored/skipped.sql", "select 0\n");
  write(root, "ignored/skipped.sql", "select 0\n");
  const checkpoints = new Checkpoints(execGit);
  const repo = await checkpoints.locate(path.join(root, "dbt"));
  assert.ok(repo);
  return { root, repo, checkpoints };
}

/** Everything a checkpoint must leave alone. */
function observe(root: string) {
  return {
    status: git(root, "status", "--porcelain"),
    index: git(root, "ls-files", "-s"),
    stash: git(root, "stash", "list"),
    head: git(root, "rev-parse", "HEAD"),
    branches: git(root, "branch", "--list"),
  };
}

test("a checkpoint leaves the branch, the index, the stash and the working tree as they were", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    assert.equal(repo.prefix, "dbt/");
    const before = observe(root);
    const created = await checkpoints.create(repo);
    assert.deepEqual(observe(root), before);
    assert.match(created.ref, new RegExp(`^${CHECKPOINT_REFS}/\\d+$`));
    assert.equal(git(root, "rev-parse", created.ref).trim(), created.commit);
    const files = git(root, "ls-tree", "-r", "--name-only", created.commit).split("\n");
    assert.ok(files.includes("dbt/models/untracked.sql"), "an untracked file is in the snapshot");
    assert.ok(!files.some((file) => file.includes("ignored")), "an ignored file is not");
    assert.equal(git(root, "show", `${created.commit}:dbt/models/b.sql`), "select 1, 2\n", "the staged edit is in it");
    assert.equal(git(root, "rev-parse", `${created.commit}^`).trim(), before.head.trim(), "HEAD is its parent");
    assert.equal(fs.readdirSync(os.tmpdir()).filter((name) => name.startsWith("dbt-s2-index-")).length, 0, "the temporary index is gone");
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("checkpoints are listed newest first and deleted by their ref", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const first = await checkpoints.create(repo, () => 1000);
    const second = await checkpoints.create(repo, () => 1000);
    assert.equal(second.createdAt, 1001, "two in the same millisecond do not share a ref");
    assert.deepEqual(
      (await checkpoints.list(repo)).map((checkpoint) => checkpoint.ref),
      [second.ref, first.ref],
    );
    await checkpoints.delete(repo, second);
    assert.deepEqual(
      (await checkpoints.list(repo)).map((checkpoint) => checkpoint.ref),
      [first.ref],
    );
    assert.equal(git(root, "for-each-ref", "refs/heads").split("\n").filter(Boolean).length, 1, "the branches are the same");
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("what changed since a checkpoint is what was edited after it, with its lines", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const created = await checkpoints.create(repo);
    assert.deepEqual(await checkpoints.changedSince(repo, created.commit), []);
    write(root, "dbt/models/a.sql", "select 1\nselect two\nselect 3\nselect 4\n");
    write(root, "dbt/models/fresh.sql", "select 5\n");
    write(root, "README.md", "changed outside the project\n");
    fs.rmSync(path.join(root, "dbt/models/b.sql"));
    fs.renameSync(path.join(root, "dbt/models/untracked.sql"), path.join(root, "dbt/models/renamed.sql"));
    const files = await checkpoints.changedSince(repo, created.commit);
    const byPath = new Map(files.map((file) => [file.path, file]));
    assert.deepEqual(byPath.get("models/a.sql"), {
      path: "models/a.sql",
      status: "modified",
      lines: [
        { start: 2, end: 2 },
        { start: 4, end: 4 },
      ],
    });
    assert.deepEqual(byPath.get("models/fresh.sql"), { path: "models/fresh.sql", status: "added", lines: [] }, "an untracked file is added");
    assert.deepEqual(byPath.get("models/b.sql"), { path: "models/b.sql", status: "deleted", lines: [] });
    assert.equal(byPath.get("models/renamed.sql")?.status, "renamed");
    assert.equal(byPath.get("models/renamed.sql")?.oldPath, "models/untracked.sql");
    assert.equal(byPath.has("README.md"), false, "a file outside the project is left out");
    assert.equal(files.length, 4);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a deletion of lines is the line before and the line after", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const created = await checkpoints.create(repo);
    write(root, "dbt/models/a.sql", "select 1\nselect 3\n");
    const [file] = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(file.lines, [{ start: 1, end: 2 }]);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("the merge-base is that of the first base branch that exists, or of the one the setting names", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const first = git(root, "rev-parse", "HEAD").trim();
    git(root, "checkout", "-q", "-b", "feature");
    write(root, "dbt/models/c.sql", "select 3\n");
    git(root, "add", "-A");
    git(root, "commit", "-q", "-m", "second");
    assert.deepEqual(await checkpoints.resolveBase(repo, ""), { kind: "found", ref: "main", mergeBase: first });
    assert.deepEqual(await checkpoints.resolveBase(repo, "feature"), { kind: "found", ref: "feature", mergeBase: git(root, "rev-parse", "HEAD").trim() });
    assert.deepEqual(await checkpoints.resolveBase(repo, "nowhere"), { kind: "none", tried: ["nowhere"] });
    const files = await checkpoints.changedSince(repo, first);
    assert.ok(files.some((file) => file.path === "models/c.sql" && file.status === "added"));
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a folder outside any repository has no checkpoints", async () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-norepo-"));
  try {
    assert.equal(await new Checkpoints(execGit).locate(folder), undefined);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

/** Every file under `.git/objects`: what the repository's object database holds. */
function objectFiles(root: string): string[] {
  const out: string[] = [];
  const walk = (dir: string) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) walk(path.join(dir, entry.name));
      else out.push(path.relative(root, path.join(dir, entry.name)));
    }
  };
  walk(path.join(root, ".git", "objects"));
  return out.sort();
}

test("a path with a space keeps its lines: git ends its header with a tab", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    write(root, "dbt/macros/my macro.sql", "{% macro m() %}1{% endmacro %}\n{% macro n() %}2{% endmacro %}\n");
    git(root, "add", "-A");
    git(root, "commit", "-q", "-m", "macro");
    const created = await checkpoints.create(repo);
    write(root, "dbt/macros/my macro.sql", "{% macro m() %}1{% endmacro %}\n{% macro n() %}two{% endmacro %}\n");
    const files = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(files, [{ path: "macros/my macro.sql", status: "modified", lines: [{ start: 2, end: 2 }] }]);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a line added to a model that reads like a diff header does not send the hunks to another file", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const created = await checkpoints.create(repo);
    write(root, "dbt/models/a.sql", "select 1\n++ b/models/b.sql\nselect 2\nselect three\n");
    const files = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(files, [
      {
        path: "models/a.sql",
        status: "modified",
        lines: [
          { start: 2, end: 2 },
          { start: 4, end: 4 },
        ],
      },
    ]);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a user's diff.relative does not make the project's files vanish", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const created = await checkpoints.create(repo);
    write(root, "dbt/models/a.sql", "select 1\nselect 2\nselect changed\n");
    git(root, "config", "diff.relative", "true");
    const files = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(files, [{ path: "models/a.sql", status: "modified", lines: [{ start: 3, end: 3 }] }]);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("an edit made in the same second as the index entry is in the snapshot, not the staged text", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    // A staged `bbbb`, then `cccc` of the same size and the same modification time (a file system with coarse
    // times does that; ctime is not trusted for the same reason): git rehashes the file only while the entry is as
    // new as the index. The copy of the index must keep the index's age, or it trusts the entry.
    git(root, "config", "core.trustctime", "false");
    const file = path.join(root, "dbt/models/racy.sql");
    const when = new Date(Date.now() - 10_000);
    write(root, "dbt/models/racy.sql", "aaaa\n");
    git(root, "add", "dbt/models/racy.sql");
    git(root, "commit", "-q", "-m", "racy");
    write(root, "dbt/models/racy.sql", "bbbb\n");
    fs.utimesSync(file, when, when);
    git(root, "add", "dbt/models/racy.sql");
    fs.utimesSync(path.join(root, ".git", "index"), when, when);
    write(root, "dbt/models/racy.sql", "cccc\n");
    fs.utimesSync(file, when, when);
    const created = await checkpoints.create(repo);
    assert.equal(git(root, "show", `${created.commit}:dbt/models/racy.sql`), "cccc\n");
    assert.match(git(root, "status", "--porcelain", "dbt/models/racy.sql"), /^MM /, "git itself sees the edit");
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a file that cannot be read and a nested repository without a commit do not stop the snapshot", async (t) => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const nested = path.join(root, "dbt/vendor");
    fs.mkdirSync(nested, { recursive: true });
    git(nested, "init", "-q");
    write(root, "dbt/models/fine.sql", "select 1\n");
    const secret = path.join(root, "dbt/models/secret.sql");
    write(root, "dbt/models/secret.sql", "select 2\n");
    fs.chmodSync(secret, 0o000);
    const readable = (() => {
      try {
        fs.readFileSync(secret);
        return true;
      } catch {
        return false;
      }
    })();
    if (readable) t.diagnostic("running as a user who reads everything: only the nested repository is tried");
    const before = observe(root);
    const created = await checkpoints.create(repo);
    const files = git(root, "ls-tree", "-r", "--name-only", created.commit).split("\n");
    assert.ok(files.includes("dbt/models/fine.sql"), "what can be read is in");
    assert.ok(files.includes("dbt/models/untracked.sql"));
    assert.deepEqual(observe(root), before);
    const changed = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(changed, []);
    fs.chmodSync(secret, 0o644);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("what changed since a checkpoint writes nothing to the object database, the index, HEAD or the stash", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const created = await checkpoints.create(repo);
    write(root, "dbt/models/brand_new.sql", "select 'never seen by git'\n");
    write(root, "dbt/models/a.sql", "select 1\nselect edited\nselect 3\n");
    const [before, objects] = [observe(root), objectFiles(root)];
    const files = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(files.map((file) => file.path).sort(), ["models/a.sql", "models/brand_new.sql"]);
    assert.deepEqual(observe(root), before);
    assert.deepEqual(objectFiles(root), objects, "no blob, tree or commit was added");
    const another = await checkpoints.create(repo);
    assert.ok(objectFiles(root).length > objects.length, "a checkpoint does keep its objects");
    assert.deepEqual((await checkpoints.changedSince(repo, another.commit)), []);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("what changed since a checkpoint is found from a linked worktree too", async () => {
  const { root, checkpoints } = await prepare();
  const linked = path.join(os.tmpdir(), `dbt-s2-linked-${process.pid}-${Date.now()}`);
  try {
    git(root, "worktree", "add", "-q", "-b", "side", linked);
    const repo = await checkpoints.locate(path.join(linked, "dbt"));
    assert.ok(repo);
    const created = await checkpoints.create(repo);
    write(linked, "dbt/models/a.sql", "select 1\nselect side\nselect 3\n");
    const [before, objects] = [observe(root), objectFiles(root)];
    const files = await checkpoints.changedSince(repo, created.commit);
    assert.deepEqual(files, [{ path: "models/a.sql", status: "modified", lines: [{ start: 2, end: 2 }] }]);
    assert.deepEqual(observe(root), before);
    assert.deepEqual(objectFiles(root), objects);
  } finally {
    fs.rmSync(linked, { recursive: true, force: true });
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("two checkpoints made at once keep their own names, and neither replaces the other", async () => {
  const { root, repo, checkpoints } = await prepare();
  try {
    const [first, second] = await Promise.all([checkpoints.create(repo, () => 5000), checkpoints.create(repo, () => 5000)]);
    assert.notEqual(first.ref, second.ref);
    const listed = (await checkpoints.list(repo)).map((checkpoint) => checkpoint.ref).sort();
    assert.deepEqual(listed, [first.ref, second.ref].sort());
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("only a folder outside a repository is 'not in a repository': any other git failure is raised", async () => {
  const answer = (code: number, stderr: string) =>
    new Checkpoints({ run: async () => ({ code, stdout: "", stderr }) });
  assert.equal(await answer(128, "fatal: not a git repository (or any of the parent directories): .git").locate("/x"), undefined);
  await assert.rejects(
    answer(128, "fatal: detected dubious ownership in repository at '/x'").locate("/x"),
    /git rev-parse failed: fatal: detected dubious ownership/,
  );
  await assert.rejects(answer(1, "boom").locate("/x"), /git rev-parse failed: boom/);
});

test("a failed git command is named by its command, not by the -c before it", () => {
  assert.equal(gitCommandOf(["-c", "core.quotePath=false", "diff", "--no-color"]), "diff");
  assert.equal(gitCommandOf(["-c", "commit.gpgsign=false", "commit-tree", "abc"]), "commit-tree");
  assert.equal(gitCommandOf(["rev-parse", "--show-toplevel"]), "rev-parse");
  assert.equal(new GitFailed(["-c", "a=b", "diff"], { code: 128, stdout: "", stderr: "fatal: bad\n" }).message, "git diff failed: fatal: bad");
});
