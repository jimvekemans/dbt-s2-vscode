import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";

// VS Code's webview setState returns the state; an effect that returns it hands React
// a cleanup that is not a function, and the panel goes blank on the next update.
test("webview effects have a block body, so they never return a value as their cleanup", () => {
  const dir = "src/webview";
  const offenders = fs
    .readdirSync(dir)
    .filter((f) => f.endsWith(".tsx") || f.endsWith(".ts"))
    .flatMap((f) =>
      fs
        .readFileSync(`${dir}/${f}`, "utf8")
        .split("\n")
        .map((line, i) => ({ line, at: `${f}:${i + 1}` }))
        .filter(({ line }) => /use(Layout)?Effect\(\s*\(\)\s*=>\s*[^{\s]/.test(line))
        .map(({ at }) => at),
    );
  assert.deepEqual(offenders, []);
});
