// Bundles the extension host, the webview, the tests and the dev harness.
import * as esbuild from "esbuild";
import * as fs from "node:fs";

const args = new Set(process.argv.slice(2));
const watch = args.has("--watch");
const production = args.has("--production");

const common = { bundle: true, sourcemap: !production, minify: production, logLevel: "info", legalComments: "none" };

const host = {
  ...common,
  entryPoints: ["src/extension.ts"],
  outfile: "out/extension.js",
  platform: "node",
  format: "cjs",
  target: "node18",
  external: ["vscode"],
};

const webview = {
  ...common,
  entryPoints: { main: "src/webview/main.tsx", results: "src/webview/results/main.tsx", plan: "src/webview/plan/main.tsx", modified: "src/webview/modified/main.tsx", docs: "src/webview/docs/main.tsx", sources: "src/webview/sources/main.tsx" },
  outdir: "out/webview",
  platform: "browser",
  format: "iife",
  target: "chrome108",
  define: { "process.env.NODE_ENV": JSON.stringify(production ? "production" : "development") },
  loader: { ".woff2": "file" },
};

const tests = {
  ...common,
  sourcemap: false,
  entryPoints: fs.readdirSync("test").filter((f) => f.endsWith(".test.ts")).map((f) => `test/${f}`),
  outdir: "out/test",
  outExtension: { ".js": ".mjs" },
  platform: "node",
  format: "esm",
  target: "node20",
  // React's server renderer is CommonJS and needs Node's own modules: it is loaded, not bundled. So is the diagram library, which asks for React.
  external: ["react", "react-dom", "react-dom/server", "react/jsx-runtime", "@xyflow/react"],
};

const harness = {
  ...common,
  entryPoints: { mock: "dev/mock.ts", resultsMock: "dev/resultsMock.ts", planMock: "dev/planMock.ts", modifiedMock: "dev/modifiedMock.ts", docsMock: "dev/docsMock.ts", sourcesMock: "dev/sourcesMock.ts" },
  outdir: "out/dev",
  platform: "browser",
  format: "iife",
  target: "chrome108",
  loader: { ".json": "json", ".md": "text" },
};

function copyHarnessFiles() {
  fs.mkdirSync("out/dev", { recursive: true });
  for (const file of ["index.html", "results.html", "plan.html", "modified.html", "docs.html", "sources.html", "themes.css"]) fs.copyFileSync(`dev/${file}`, `out/dev/${file}`);
}

if (args.has("--tests")) {
  await esbuild.build(tests);
} else if (args.has("--dev")) {
  // The webviews in a browser, with a mock VS Code API: a synthetic graph, and result pages.
  const devWebview = { ...webview, outdir: "out/dev/webview" };
  copyHarnessFiles();
  if (args.has("--once")) {
    await Promise.all([esbuild.build(devWebview), esbuild.build(harness)]);
  } else {
    const [a, b] = await Promise.all([esbuild.context(devWebview), esbuild.context(harness)]);
    await Promise.all([a.watch(), b.watch()]);
    const { port } = await b.serve({ servedir: "out/dev", host: "127.0.0.1", port: 5199 });
    console.log(`Lineage harness: http://localhost:${port}/?theme=dark   (themes: light, dark, hc; states: ?state=column|indexing|...)`);
    console.log(`Plan harness: http://localhost:${port}/plan.html?theme=dark&state=profile   (states: explain, profile, wide, none, working, error)`);
    console.log(`Modified harness: http://localhost:${port}/modified.html?theme=dark&state=rows   (states: see dev/modifiedMock.ts)`);
    console.log(`Documentation harness: http://localhost:${port}/docs.html?theme=dark&state=model   (states: see dev/docsMock.ts)`);
    console.log(`Sources harness: http://localhost:${port}/sources.html?theme=dark&state=many   (states: see dev/sourcesMock.ts)`);
    console.log(`Results harness: http://localhost:${port}/results.html?theme=dark&state=probe   (states: see dev/resultsMock.ts)`);
  }
} else if (watch) {
  const contexts = await Promise.all([esbuild.context(host), esbuild.context(webview)]);
  await Promise.all(contexts.map((c) => c.watch()));
} else {
  await Promise.all([esbuild.build(host), esbuild.build(webview)]);
}
