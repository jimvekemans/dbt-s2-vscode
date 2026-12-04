import assert from "node:assert/strict";
import { test } from "node:test";
import { isProjectFolderEvent } from "../src/watch";

test("folder events inside the project are forwarded; files, tooling folders and outside paths are not", () => {
  const root = "/work/shop";
  assert.equal(isProjectFolderEvent(root, "/work/shop/models/wide"), true);
  assert.equal(isProjectFolderEvent(root, "/work/shop/macros/helpers"), true);
  assert.equal(isProjectFolderEvent(root, "/work/shop/models/wide/a.sql"), false, "files go through the file watcher");
  assert.equal(isProjectFolderEvent(root, "/work/shop/.git/objects/ab"), false);
  assert.equal(isProjectFolderEvent(root, "/work/shop/target/compiled"), false);
  assert.equal(isProjectFolderEvent(root, "/work/shop/dbt_packages/dbt_utils"), false);
  assert.equal(isProjectFolderEvent(root, "/work/shop"), false);
  assert.equal(isProjectFolderEvent(root, "/work/other/models"), false);
});
