import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { PANEL_VIEW_KEYS } from "../src/panelTabs";
import { TOUR_STEPS } from "../src/tourText";

// Runs as out/test/manifest.test.mjs: the extension's folder is two up.
const dir = (file: string) => fileURLToPath(new URL(`../../${file}`, import.meta.url));
const manifest = JSON.parse(fs.readFileSync(dir("package.json"), "utf8"));
const REPO = "https://github.com/jimvekemans/dbt-s2-vscode";

test("the package says who publishes it, under what licence, and where to find it", () => {
  assert.equal(manifest.name, "dbt-s2");
  assert.equal(manifest.publisher, "jimvekemans");
  assert.equal("private" in manifest, false, "vsce refuses a private package");
  assert.equal(manifest.license, "Apache-2.0");
  assert.equal(manifest.repository.type, "git");
  assert.equal(manifest.repository.url, `${REPO}.git`);
  assert.equal(manifest.homepage, REPO);
  assert.equal(manifest.bugs.url, `${REPO}/issues`);
  assert.deepEqual(manifest.keywords, ["dbt", "singlestore", "sql", "lineage", "jinja"]);
  assert.deepEqual(manifest.extensionKind, ["workspace"], "it reads the project's files and starts programs: it runs where the folder is");
  const allowed = ["Programming Languages", "Snippets", "Linters", "Formatters", "Visualization"];
  assert.ok(manifest.categories.length > 0 && manifest.categories.every((c: string) => allowed.includes(c)), manifest.categories.join(", "));
});

test("the icon is a 256 by 256 PNG that ships", () => {
  assert.equal(manifest.icon, "media/icon.png");
  const png = fs.readFileSync(dir(manifest.icon));
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  assert.equal(png.readUInt32BE(16), 256);
  assert.equal(png.readUInt32BE(20), 256);
  assert.ok(ignoreRules().includes("!media/**"));
});

function ignoreRules(): string[] {
  return fs.readFileSync(dir(".vscodeignore"), "utf8").split("\n").map((l) => l.trim());
}

test("the package keeps the list of downloads and the texts that must travel with it", () => {
  const rules = ignoreRules();
  for (const file of ["binaries.json", "CHANGELOG.md", "LICENSE.txt", "THIRD-PARTY-NOTICES.txt"]) {
    assert.ok(rules.includes(`!${file}`), file);
  }
});

test("the extension is found by its id: publisher.name", () => {
  const id = `${manifest.publisher}.${manifest.name}`;
  assert.equal(manifest.contributes.configurationDefaults["[jinja-sql]"]["editor.defaultFormatter"], id);
  const suite = fs.readFileSync(dir("e2e/suite.cjs"), "utf8");
  assert.ok(suite.includes(`getExtension("${id}")`));
  assert.ok(!suite.includes("dbt-s2.dbt-s2"));
});

test("every webview that esbuild builds is allowed into the package, script and style", () => {
  const build = fs.readFileSync(dir("esbuild.mjs"), "utf8");
  // `const webview = { ... entryPoints: { main: "...", results: "..." }, outdir: "out/webview" ...`
  const block = /const webview = \{[\s\S]*?entryPoints: \{([^}]*)\}[\s\S]*?outdir: "out\/webview"/.exec(build);
  assert.ok(block, "esbuild.mjs has a `webview` build with entry points and `outdir: out/webview`");
  const names = [...block[1].matchAll(/(\w+):\s*"/g)].map((match) => match[1]);
  assert.ok(names.length >= 4, `the entry points were read: ${names.join(", ")}`);
  const rules = ignoreRules();
  for (const name of names) {
    for (const extension of ["js", "css"]) assert.ok(rules.includes(`!out/webview/${name}.${extension}`), `.vscodeignore lacks !out/webview/${name}.${extension}: the tab would be blank in the package`);
  }
});

test("every file a panel loads from out/webview is built by esbuild", () => {
  const build = fs.readFileSync(dir("esbuild.mjs"), "utf8");
  const built = [...(/const webview = \{[\s\S]*?entryPoints: \{([^}]*)\}/.exec(build)?.[1] ?? "").matchAll(/(\w+):\s*"/g)].map((match) => match[1]);
  for (const panel of ["modifiedPanel.ts", "docsPanel.ts", "planPanel.ts", "resultsPanel.ts", "lineagePanel.ts", "sources.ts"]) {
    const source = fs.readFileSync(dir(`src/${panel}`), "utf8");
    for (const file of source.matchAll(/"(\w+)\.(?:js|css)"/g)) assert.ok(built.includes(file[1]), `${panel} loads ${file[1]}, which esbuild.mjs does not build`);
  }
});

test("the Documentation tab is a panel container with one webview view, offered by its own key, and Show Documentation reaches it", () => {
  const { viewsContainers, views, commands, menus } = manifest.contributes;
  assert.equal(viewsContainers.panel.find((entry: { id: string }) => entry.id === "dbtS2Docs")?.title, "Documentation");
  assert.deepEqual(views.dbtS2Docs, [{ type: "webview", id: "dbtS2.docs", name: "Documentation", when: PANEL_VIEW_KEYS.docs }]);
  assert.equal(PANEL_VIEW_KEYS.docs, "dbtS2.docsView");
  const command = commands.find((entry: { command: string }) => entry.command === "dbtS2.showDocs");
  assert.deepEqual([command?.category, command?.title], ["dbt S2", "Show Documentation"]);
  assert.ok(menus.commandPalette.some((entry: { command: string; when?: string }) => entry.command === "dbtS2.showDocs" && entry.when !== "false"), "in the Command Palette");
  const context = menus["editor/context"].find((entry: { command: string }) => entry.command === "dbtS2.showDocs");
  assert.ok(context, "in the editor's menu");
  // The file types of its `when` are a model's SQL and a properties file, nothing else.
  const pattern = /resourceExtname =~ \/(.+?)\/ /.exec(`${context.when} `)?.[1];
  assert.ok(pattern, context.when);
  for (const extension of [".sql", ".yml", ".yaml"]) assert.match(extension, new RegExp(pattern), extension);
  for (const extension of [".md", ".csv", ".json", ".yml.bak", ".sqlx"]) assert.doesNotMatch(extension, new RegExp(pattern), extension);
  assert.match(context.when, /dbtS2\.active/);
  assert.match(context.when, /!dbtS2\.editorScratch/);
});

test("the extension has no AI integration: no language model, chat, tool or MCP contribution, and no dependency for one", () => {
  for (const key of ["chatParticipants", "languageModelTools", "languageModelChatProviders", "languageModels", "mcpServerDefinitionProviders", "chatInstructions", "chatPromptFiles", "chatSkills"]) {
    assert.equal(key in manifest.contributes, false, `contributes.${key}`);
  }
  assert.equal(manifest.dependencies, undefined, "the extension bundles its code: it has no runtime dependency");
  const aiSetting = /\b(ai|llm|copilot|openai|anthropic|model provider|language model)\b/i;
  for (const [name, setting] of Object.entries<{ description?: string; markdownDescription?: string }>(manifest.contributes.configuration.properties)) {
    assert.doesNotMatch(`${name} ${setting.description ?? ""} ${setting.markdownDescription ?? ""}`, aiSetting, name);
  }
  assert.equal(manifest.extensionDependencies, undefined, "no other extension is needed, a chat one least of all");
  assert.equal(manifest.enabledApiProposals, undefined);
  // Every source of the extension and its webviews: no language-model or chat API of the editor, and no client of a provider.
  const hook = /vscode\.(lm|chat)\b|LanguageModel(Chat|Tool|Text)|ChatParticipant|api\.(openai|anthropic)\.com|generativelanguage\.googleapis/;
  const sources = fs.readdirSync(dir("src"), { recursive: true, encoding: "utf8" }).filter((file) => /\.tsx?$/.test(file));
  assert.ok(sources.length > 100, "the walk found the sources");
  for (const file of sources) {
    assert.doesNotMatch(fs.readFileSync(dir(`src/${file}`), "utf8"), hook, file);
  }
});

test("the e2e control channel answers only a request with its token, from a local Host, as JSON", async () => {
  const { createRequire } = await import("node:module");
  const guard = createRequire(import.meta.url)(dir("e2e/driver/guard.cjs"));
  const good = { "x-control-token": "secret", host: "127.0.0.1:9230", "content-type": "application/json" };
  assert.equal(guard.refusal(good, "secret", 9230), undefined);
  assert.equal(guard.refusal({ ...good, "content-type": "application/json; charset=utf-8" }, "secret", 9230), undefined);
  assert.ok(guard.refusal({ ...good, "x-control-token": undefined }, "secret", 9230), "a page that cannot read the token");
  assert.ok(guard.refusal({ ...good, "x-control-token": "guess" }, "secret", 9230));
  assert.ok(guard.refusal({ ...good, "content-type": "text/plain" }, "secret", 9230), "a cross-site form or fetch without preflight");
  assert.ok(guard.refusal({ ...good, host: "evil.example:9230" }, "secret", 9230), "DNS rebinding");
  assert.ok(guard.refusal(good, "", 9230), "no token known, nobody is let in");
});

// The getting-started tour: a walkthrough of the package's own, whose images and links must exist.
const walkthrough = manifest.contributes.walkthroughs?.[0];
interface Step {
  id: string;
  title: string;
  description: string;
  media: { image?: string; altText?: string; markdown?: string };
  completionEvents?: string[];
}
const steps: Step[] = walkthrough?.steps ?? [];
const contributedCommands: string[] = manifest.contributes.commands.map((c: { command: string }) => c.command);
const contributedViews: string[] = Object.values<Array<{ id: string }>>(manifest.contributes.views).flatMap((views) => views.map((v) => v.id));

/** Whether `.vscodeignore` lets a package-relative file into the package: its own `!` line, or one for a folder above it. */
function packaged(file: string): boolean {
  const rules = ignoreRules();
  const parts = file.split("/");
  const lines = [`!${file}`, ...parts.slice(0, -1).map((_, at) => `!${parts.slice(0, at + 1).join("/")}/**`)];
  return lines.some((line) => rules.includes(line));
}

/** The sentence of a step and its one button, as the step list shows them. */
function parts(step: Step): { sentence: string; buttons: string[] } {
  const [sentence, ...rest] = step.description.split("\n");
  return { sentence, buttons: rest };
}

test("the package has one walkthrough, dbtS2.gettingStarted, of five or six steps with their own ids", () => {
  assert.equal(manifest.contributes.walkthroughs.length, 1);
  assert.equal(walkthrough.id, "dbtS2.gettingStarted");
  assert.equal(walkthrough.title, "Get started with dbt S2");
  assert.ok(walkthrough.description.length > 0 && walkthrough.description.length <= 90 && !walkthrough.description.includes("\n"), "one plain line saying what it is for");
  assert.ok(steps.length >= 5 && steps.length <= 6, `${steps.length} steps`);
  assert.equal(new Set(steps.map((s) => s.id)).size, steps.length, "step ids repeat");
});

test("a step is a title that states the outcome, one short sentence and one button, with no markup", () => {
  for (const step of steps) {
    assert.ok(step.title.length > 0 && step.title.length <= 40, `${step.id}: a short title`);
    const { sentence, buttons } = parts(step);
    assert.ok(sentence.split(/\s+/).length <= 16, `${step.id}: a sentence of 16 words at most: ${sentence}`);
    assert.ok(sentence.endsWith("."), `${step.id}: the sentence ends with a full stop`);
    assert.doesNotMatch(sentence, /[\[\]*]|(^|\s)_|_(\s|$)|^\s*[-\d]+[.)]?\s/, `${step.id}: no list, emphasis or link in the sentence`);
    assert.equal(buttons.length, 1, `${step.id}: one primary button`);
    assert.match(buttons[0], /^\[[^\]]{3,32}\]\((command:[^)\s]+|https:\/\/[^)\s]+)\)$/, `${step.id}: the button is one link with a short label`);
    // VS Code shows no inline code in a step's title or description: a backtick would be printed as it is.
    assert.doesNotMatch(step.title, /`/, `${step.id}: a backtick in the title is shown as a backtick`);
    assert.doesNotMatch(step.description, /`/, `${step.id}: a backtick in the description is shown as a backtick`);
  }
});

/** The width and height of a PNG, from its header. */
function pngSize(file: string): { width: number; height: number } {
  const png = fs.readFileSync(dir(file));
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], `${file} is a PNG`);
  return { width: png.readUInt32BE(16), height: png.readUInt32BE(20) };
}

test("every step shows one image, cropped to the feature, that exists, is packaged and is small", () => {
  assert.ok(ignoreRules().includes("!media/walkthrough/**"), ".vscodeignore lacks !media/walkthrough/**");
  for (const step of steps) {
    assert.equal(step.media.markdown, undefined, `${step.id}: a picture, not a page`);
    const file = step.media.image ?? "";
    assert.match(file, /^media\/walkthrough\/[a-z0-9-]+\.png$/, `${step.id}: a PNG of media/walkthrough`);
    assert.equal(file, `media/walkthrough/${step.id}.png`, `${step.id}: its image is media/walkthrough/<step>.png`);
    assert.ok(fs.existsSync(dir(file)), `${file} does not exist`);
    assert.ok(packaged(file), `${file} is not allowed into the package by .vscodeignore`);
    assert.ok(fs.statSync(dir(file)).size <= 300_000, `${file} is over 300 KB`);
    // The pane is about 450 pixels wide: a picture is cropped to the one thing it shows, at most about twice that, so that its text is shown near full size.
    const { width, height } = pngSize(file);
    assert.ok(width >= 400 && width <= 1040, `${file} is ${width} pixels wide: crop to 400-1040`);
    assert.ok(height >= 200 && height <= 800, `${file} is ${height} pixels high`);
    assert.ok((step.media.altText ?? "").length >= 20, `${step.id}: the image has alt text that says what it shows`);
  }
});

test("the folder of the walkthrough holds the images of its steps and nothing else", () => {
  const files = fs.readdirSync(dir("media/walkthrough")).sort();
  assert.deepEqual(files, steps.map((s) => `${s.id}.png`).sort());
});

test("every button is a contributed command or the link of its step's completion, and every step can tick", () => {
  const links: string[] = [];
  for (const step of steps) {
    const target = /^\[[^\]]*\]\((.+)\)$/.exec(parts(step).buttons[0])![1];
    const events = step.completionEvents ?? [];
    assert.ok(events.length > 0, `${step.id}: nothing ticks it off`);
    if (target.startsWith("command:")) {
      const command = target.slice("command:".length);
      assert.ok(contributedCommands.includes(command), `${command} is not a command of package.json`);
      links.push(command);
      // A walkthrough ticks a step off for the command its button ran, not for what that command runs in turn.
      assert.ok(events.includes(`onCommand:${command}`), `${step.id}: its own button does not tick it`);
    } else {
      assert.ok(events.includes(`onLink:${target}`), `${step.id}: the link ${target} ticks the step`);
    }
    for (const event of events) {
      if (event.startsWith("onCommand:")) assert.ok(contributedCommands.includes(event.slice("onCommand:".length)), `${step.id}: ${event} is not a command of package.json`);
    }
  }
  assert.ok(links.length >= 4, "the links were read");
});

test("every other completion event names a view, a setting or a link the package contributes", () => {
  const settings = Object.keys(manifest.contributes.configuration.properties);
  for (const step of steps) {
    for (const event of step.completionEvents ?? []) {
      if (event.startsWith("onView:")) assert.ok(contributedViews.includes(event.slice("onView:".length)), `${step.id}: ${event}`);
      else if (event.startsWith("onSettingChanged:")) assert.ok(settings.includes(event.slice("onSettingChanged:".length)), `${step.id}: ${event}`);
      else assert.ok(event.startsWith("onCommand:") || event.startsWith("onLink:https://"), `${step.id}: ${event} is not an event of a walkthrough step`);
    }
  }
});

test("a button that needs a model opens one first, and no button reaches for the warehouse", () => {
  const buttons = steps.map((s) => parts(s).buttons[0]).join("\n");
  for (const command of ["dbtS2.goLive", "dbtS2.syncCatalog", "dbtS2.explain", "dbtS2.runScratchFile", "dbtS2.previewModel"]) {
    assert.ok(!buttons.includes(command), `${command} needs a warehouse: not a button of the first minute`);
  }
  for (const { command, then } of Object.values(TOUR_STEPS)) {
    const contributed = manifest.contributes.commands.find((c: { command: string }) => c.command === command);
    assert.ok(contributed, `${command} is contributed`);
    assert.ok(manifest.contributes.menus.commandPalette.some((m: { command: string; when?: string }) => m.command === command && m.when === "false"), `${command} is kept out of the palette`);
    assert.ok(contributedCommands.includes(then), `${then} is a command of package.json`);
    assert.ok(buttons.includes(`command:${command})`), `${command} is the button of a step`);
  }
});

test("the tour opens from the palette, and its setting is on by default and set by the user only", () => {
  const command = manifest.contributes.commands.find((c: { command: string }) => c.command === "dbtS2.openGettingStarted");
  assert.deepEqual([command.category, command.title], ["dbt S2", "Get Started"]);
  assert.equal(manifest.contributes.menus.commandPalette.some((m: { command: string; when?: string }) => m.command === command.command && m.when === "false"), false, "always in the palette");
  const setting = manifest.contributes.configuration.properties["dbtS2.gettingStarted.openOnFirstStart"];
  assert.equal(setting.type, "boolean");
  assert.equal(setting.default, true);
  assert.equal(setting.scope, "application");
});
