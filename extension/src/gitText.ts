// What git prints, read into the changed files the server maps to nodes. No I/O, no `vscode`:
// unit-tested.

import type { ChangedFile } from "./generated/ChangedFile";
import type { ChangedLines } from "./generated/ChangedLines";
import type { ChangeStatus } from "./generated/ChangeStatus";

/** One line of `git diff --name-status -z -M`: repository-relative. */
export interface GitChange {
  status: ChangeStatus;
  path: string;
  /** Where a renamed file was. */
  oldPath?: string;
}

/**
 * `git diff --name-status -z -M`: `M\0path\0`, and `R100\0old\0new\0` for a rename. A copy is a
 * new file; a changed type (file to link) is a change.
 */
export function parseNameStatus(output: string): GitChange[] {
  const fields = output.split("\0");
  const changes: GitChange[] = [];
  for (let at = 0; at < fields.length; ) {
    const code = fields[at++];
    if (code === "") continue;
    const letter = code[0];
    if (letter === "R" || letter === "C") {
      const [from, to] = [fields[at++], fields[at++]];
      if (to === undefined) break;
      changes.push(letter === "R" ? { status: "renamed", path: to, oldPath: from } : { status: "added", path: to });
      continue;
    }
    const path = fields[at++];
    if (path === undefined) break;
    if (letter === "A") changes.push({ status: "added", path });
    else if (letter === "D") changes.push({ status: "deleted", path });
    else changes.push({ status: "modified", path });
  }
  return changes;
}

/** A path as git writes it in a diff header: plain, or in quotes with C escapes (`\t`, `\"`, `\303\251`). */
export function unquotePath(text: string): string {
  if (!text.startsWith('"') || !text.endsWith('"')) return text;
  const bytes: number[] = [];
  const body = [...text.slice(1, -1)];
  const simple: Record<string, number> = { t: 9, n: 10, r: 13, a: 7, b: 8, f: 12, v: 11, '"': 34, "\\": 92 };
  for (let at = 0; at < body.length; at++) {
    if (body[at] !== "\\") {
      bytes.push(...Buffer.from(body[at]));
      continue;
    }
    const next = body[++at];
    const octal = /^[0-7]{3}$/.exec(body.slice(at, at + 3).join(""));
    if (octal) {
      bytes.push(parseInt(octal[0], 8));
      at += 2;
    } else if (next in simple) bytes.push(simple[next]);
    else bytes.push(...Buffer.from(`\\${next ?? ""}`));
  }
  return Buffer.from(bytes).toString("utf8");
}

/**
 * The path of a `--- ` or `+++ ` header line. Git ends the path with a TAB when it contains a space, so
 * a path that is not quoted cannot hold a TAB of its own, and one TAB at the end is not part of the path.
 */
export function headerPath(text: string): string {
  return unquotePath(text.endsWith("\t") ? text.slice(0, -1) : text);
}

/** The lines of a hunk `@@ -a,b +c,d @@` on the new side. A hunk that only deletes is the line before and the line after. */
export function newSideLines(header: string): ChangedLines | undefined {
  const found = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@/.exec(header);
  if (!found) return undefined;
  const start = Number(found[1]);
  const count = found[2] === undefined ? 1 : Number(found[2]);
  if (count === 0) return { start: Math.max(start, 1), end: start + 1 };
  return { start, end: start + count - 1 };
}

/**
 * The hunks of `git diff -U0 -M --src-prefix=a/ --dst-prefix=b/`, by the path of the new side.
 * A file that is only deleted or renamed has none.
 */
export function parseHunks(diff: string): Map<string, ChangedLines[]> {
  const hunks = new Map<string, ChangedLines[]>();
  let current: string | undefined;
  // The lines of the hunk still to come: the counts of its header are exact, so a content line that
  // reads like a header (`++ b/x.sql` added, shown as `+++ b/x.sql`) is never taken for one.
  let old = 0;
  let added = 0;
  for (const line of diff.split("\n")) {
    const inHunk = old > 0 || added > 0;
    if (inHunk && line.startsWith("\\")) continue; // "\ No newline at end of file"
    if (inHunk && /^[-+ ]/.test(line)) {
      if (line[0] !== "+") old = Math.max(old - 1, 0);
      if (line[0] !== "-") added = Math.max(added - 1, 0);
      continue;
    }
    old = 0;
    added = 0;
    if (line.startsWith("diff --git ")) current = undefined;
    else if (line.startsWith("+++ ")) {
      const target = headerPath(line.slice(4));
      current = target === "/dev/null" ? undefined : target.replace(/^b\//, "");
    } else if (line.startsWith("@@")) {
      const counts = /^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@/.exec(line);
      old = counts ? (counts[1] === undefined ? 1 : Number(counts[1])) : 0;
      added = counts ? (counts[2] === undefined ? 1 : Number(counts[2])) : 0;
      const lines = newSideLines(line);
      if (lines && current !== undefined) hunks.set(current, [...(hunks.get(current) ?? []), lines]);
    }
  }
  return hunks;
}

/** The files as the server reads them, still repository-relative: added and deleted files have no lines. */
export function joinChanges(changes: GitChange[], hunks: Map<string, ChangedLines[]>): ChangedFile[] {
  return changes.map((change) => {
    const whole = change.status === "added" || change.status === "deleted";
    const file: ChangedFile = { path: change.path, status: change.status, lines: whole ? [] : (hunks.get(change.path) ?? []) };
    if (change.oldPath !== undefined) file.oldPath = change.oldPath;
    return file;
  });
}

/**
 * Repository-relative to project-relative: `prefix` is where the project is in the repository
 * (`dbt/`, or empty). A file outside the project is dropped; a rename that crosses its edge is a
 * new file or a deleted one.
 */
export function relativeToProject(files: ChangedFile[], prefix: string): ChangedFile[] {
  const inside = (path: string) => path.startsWith(prefix);
  const strip = (path: string) => path.slice(prefix.length);
  const kept: ChangedFile[] = [];
  for (const file of files) {
    const oldInside = file.oldPath !== undefined && inside(file.oldPath);
    if (file.status === "renamed" && inside(file.path) && !oldInside) {
      kept.push({ path: strip(file.path), status: "added", lines: [] });
    } else if (file.status === "renamed" && !inside(file.path) && oldInside) {
      kept.push({ path: strip(file.oldPath!), status: "deleted", lines: [] });
    } else if (inside(file.path)) {
      const moved = file.oldPath === undefined ? {} : { oldPath: strip(file.oldPath) };
      kept.push({ ...file, ...moved, path: strip(file.path) });
    }
  }
  return kept;
}
