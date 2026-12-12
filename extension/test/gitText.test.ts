import assert from "node:assert/strict";
import { test } from "node:test";
import { headerPath, joinChanges, newSideLines, parseHunks, parseNameStatus, relativeToProject, unquotePath } from "../src/gitText";

test("name-status reads modified, added, deleted, renamed and copied files", () => {
  const output = ["M", "models/a.sql", "A", "models/b.sql", "D", "models/c.sql", "R087", "models/old.sql", "models/new.sql", "C100", "x.sql", "y.sql", "T", "link", ""].join("\0");
  assert.deepEqual(parseNameStatus(output), [
    { status: "modified", path: "models/a.sql" },
    { status: "added", path: "models/b.sql" },
    { status: "deleted", path: "models/c.sql" },
    { status: "renamed", path: "models/new.sql", oldPath: "models/old.sql" },
    { status: "added", path: "y.sql" },
    { status: "modified", path: "link" },
  ]);
  assert.deepEqual(parseNameStatus(""), []);
});

test("a hunk is its lines on the new side; one that only deletes is the line before and the line after", () => {
  assert.deepEqual(newSideLines("@@ -3 +3 @@ select"), { start: 3, end: 3 });
  assert.deepEqual(newSideLines("@@ -3,2 +3,4 @@"), { start: 3, end: 6 });
  assert.deepEqual(newSideLines("@@ -5,2 +4,0 @@"), { start: 4, end: 5 });
  assert.deepEqual(newSideLines("@@ -1,2 +0,0 @@"), { start: 1, end: 1 }, "the top of the file has no line before");
  assert.deepEqual(newSideLines("@@ -0,0 +1,3 @@"), { start: 1, end: 3 });
  assert.equal(newSideLines("not a hunk"), undefined);
});

const DIFF = `diff --git a/models/a.sql b/models/a.sql
index 1111111..2222222 100644
--- a/models/a.sql
+++ b/models/a.sql
@@ -2 +2 @@ select
-old
+new
@@ -9,2 +8,0 @@ from
-x
-y
diff --git a/models/old.sql b/models/new.sql
similarity index 100%
rename from models/old.sql
rename to models/new.sql
diff --git a/models/c.sql b/models/c.sql
deleted file mode 100644
index 3333333..0000000
--- a/models/c.sql
+++ /dev/null
@@ -1,2 +0,0 @@
-gone
-gone
diff --git a/models/b.sql b/models/b.sql
new file mode 100644
index 0000000..4444444
--- /dev/null
+++ b/models/b.sql
@@ -0,0 +1,2 @@
+one
+two
diff --git "a/models/caf\\303\\251.sql" "b/models/caf\\303\\251.sql"
--- "a/models/caf\\303\\251.sql"
+++ "b/models/caf\\303\\251.sql"
@@ -4 +4,2 @@
-a
+b
+c
`;

test("hunks are read per file by the path of the new side; a renamed or deleted file has none", () => {
  const hunks = parseHunks(DIFF);
  assert.deepEqual(hunks.get("models/a.sql"), [
    { start: 2, end: 2 },
    { start: 8, end: 9 },
  ]);
  assert.equal(hunks.has("models/new.sql"), false);
  assert.equal(hunks.has("models/c.sql"), false);
  assert.deepEqual(hunks.get("models/b.sql"), [{ start: 1, end: 2 }]);
  assert.deepEqual(hunks.get("models/café.sql"), [{ start: 4, end: 5 }]);
});

test("quoted paths are read as git writes them", () => {
  assert.equal(unquotePath('"a\\tb\\"c\\\\"'), 'a\tb"c\\');
  assert.equal(unquotePath('"caf\\303\\251"'), "café");
  assert.equal(unquotePath("plain"), "plain");
});

test("added and deleted files have no lines, a renamed one keeps its old path", () => {
  const files = joinChanges(
    [
      { status: "added", path: "models/b.sql" },
      { status: "deleted", path: "models/c.sql" },
      { status: "modified", path: "models/a.sql" },
      { status: "renamed", path: "models/new.sql", oldPath: "models/old.sql" },
    ],
    parseHunks(DIFF),
  );
  assert.deepEqual(files, [
    { path: "models/b.sql", status: "added", lines: [] },
    { path: "models/c.sql", status: "deleted", lines: [] },
    {
      path: "models/a.sql",
      status: "modified",
      lines: [
        { start: 2, end: 2 },
        { start: 8, end: 9 },
      ],
    },
    { path: "models/new.sql", status: "renamed", lines: [], oldPath: "models/old.sql" },
  ]);
});

test("paths are made relative to the project, and files outside it are dropped", () => {
  const files = [
    { path: "dbt/models/a.sql", status: "modified" as const, lines: [{ start: 1, end: 1 }] },
    { path: "README.md", status: "modified" as const, lines: [] },
    { path: "dbt/models/new.sql", status: "renamed" as const, oldPath: "dbt/models/old.sql", lines: [] },
    { path: "dbt/models/moved_in.sql", status: "renamed" as const, oldPath: "other/moved_in.sql", lines: [] },
    { path: "other/moved_out.sql", status: "renamed" as const, oldPath: "dbt/models/moved_out.sql", lines: [] },
  ];
  assert.deepEqual(relativeToProject(files, "dbt/"), [
    { path: "models/a.sql", status: "modified", lines: [{ start: 1, end: 1 }] },
    { path: "models/new.sql", status: "renamed", oldPath: "models/old.sql", lines: [] },
    { path: "models/moved_in.sql", status: "added", lines: [] },
    { path: "models/moved_out.sql", status: "deleted", lines: [] },
  ]);
  assert.equal(relativeToProject(files, "").length, 5);
});

test("git ends the header path of a file with a space by a tab, and that tab is not part of the path", () => {
  const diff = ["diff --git a/models/my model.sql b/models/my model.sql", "--- a/models/my model.sql\t", "+++ b/models/my model.sql\t", "@@ -2 +2 @@", "-a", "+b", ""].join("\n");
  assert.deepEqual(parseHunks(diff).get("models/my model.sql"), [{ start: 2, end: 2 }]);
  assert.equal(headerPath("b/my model.sql\t"), "b/my model.sql");
  assert.equal(headerPath('"b/my\\tmodel.sql"\t'), "b/my\tmodel.sql");
  assert.equal(headerPath("b/plain.sql"), "b/plain.sql");
});

test("an added line that reads like a file header is a line of its file, not a new file", () => {
  const diff = [
    "diff --git a/models/a.sql b/models/a.sql",
    "--- a/models/a.sql",
    "+++ b/models/a.sql",
    "@@ -3,0 +4,2 @@",
    "+++ b/models/other.sql",
    "+@@ -1 +1 @@",
    "@@ -9 +10 @@",
    "-x",
    "+y",
    "\\ No newline at end of file",
    "diff --git a/models/c.sql b/models/c.sql",
    "--- a/models/c.sql",
    "+++ b/models/c.sql",
    "@@ -1 +1 @@",
    "---- a/models/d.sql",
    "++++ b/models/d.sql",
    "",
  ].join("\n");
  const hunks = parseHunks(diff);
  assert.deepEqual(hunks.get("models/a.sql"), [
    { start: 4, end: 5 },
    { start: 10, end: 10 },
  ]);
  assert.deepEqual(hunks.get("models/c.sql"), [{ start: 1, end: 1 }]);
  assert.equal(hunks.has("models/other.sql"), false);
  assert.equal(hunks.has("models/d.sql"), false);
});

test("an emoji in a quoted path is not cut in half", () => {
  assert.equal(unquotePath('"a\\tb \u{1F600}.sql"'), "a\tb \u{1F600}.sql");
  assert.equal(unquotePath('"\\360\\237\\230\\200 \u{1F600}"'), "\u{1F600} \u{1F600}");
});
