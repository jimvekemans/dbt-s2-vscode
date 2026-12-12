// The Modified tab: what the host and the webview tell each other, and the words on it. No `vscode`
// import: shared by both bundles, and unit-tested.

import type { Checkpoint } from "./checkpoints";
import type { ModifiedNote } from "./generated/ModifiedNote";
import type { ModifiedRow } from "./generated/ModifiedRow";
import type { ModifiedStateMode } from "./generated/ModifiedStateMode";
import type { ModifiedVerb } from "./generated/ModifiedVerb";

export const MODIFIED_MODES: readonly ModifiedStateMode[] = ["none", "defer", "clone"];
export const MODIFIED_VERBS: readonly ModifiedVerb[] = ["build", "run", "test", "seed", "snapshot", "compile"];

export const MODE_LABELS: Record<ModifiedStateMode, string> = { none: "None", defer: "Defer", clone: "Clone" };
/** Said by the tooltip of each segment of Mode. */
export const MODE_HINTS: Record<ModifiedStateMode, string> = {
  none: "None: dbt reads upstream tables from the target schema.",
  defer: "Defer: dbt reads what is not selected from the schema of the state folder.",
  clone: "Clone: first clone the direct parents the nodes read from the state folder's schema, then run.",
};

/** The two things the primary button can run. */
export type ScopeChoice = "modified" | "chain";
export const SCOPE_CHOICES: readonly ScopeChoice[] = ["modified", "chain"];
export const SCOPE_HINTS: Record<ScopeChoice, string> = {
  modified: "Modified: the nodes listed below.",
  chain: "Chain: the listed nodes and everything between them, as dbt's state:modified sees it. dbt compares with the manifest.json of the state folder, so it can differ from the list.",
};
export const scopeLabel = (scope: ScopeChoice, extra: number): string => (scope === "modified" ? "Modified" : extra > 0 ? `Chain +${extra}` : "Chain");

export const DEFAULT_STATE_PATH = "artifacts";
export const SINCE_MERGE_BASE = "mergeBase";

export const NO_PROJECT = "Open a dbt project to see what changed in it.";
export const NO_GIT = "This project is not in a git repository. The Modified tab compares the working tree with a checkpoint, and needs git.";
export const NO_CHECKPOINT = "No checkpoint yet. Create one: what you change from then on is listed here.";
export const INDEXING = "dbt S2 is still indexing the project. The list follows.";
export const GIT_MISSING = "git is not installed, or not on the PATH.";
export const GIT_FAILED = "The changes could not be read.";
export const STALE_NOTE = "The manifest is older than this checkpoint, so Chain can include nodes the list does not.";
export const DELETE_BUTTON = "Delete Checkpoint";

/** Tooltips and accessible names of the toolbar. */
export const TIPS = {
  since: "Compare with",
  mode: "Mode",
  scope: "Run",
  state: "State folder",
  chooseState: "Choose the state folder",
  command: "Show the command",
  commandHide: "Hide the command",
  copy: "Copy the command",
  copied: "Copied",
  verb: "dbt command",
} as const;

/** What a state without rows offers as its one next step. */
export const EMPTY_ACTIONS = {
  noProject: "Open Folder",
  noGit: "Open Source Control",
  noCheckpoint: "Create Checkpoint",
  nothing: "Refresh",
  failed: "Retry",
} as const;
export const NOTHING_TO_BUILD = "Nothing that can be built changed.";
export const NOTHING_HINT = "Edit and save a model: it shows up here.";
export const CHOOSE_STATE_FOLDER = "Choose state folder";
export const SAME_REASON = "Same reason as above.";

export function nothingChanged(since: string): string {
  return `Nothing changed since ${since}.`;
}

export function noBaseRef(tried: string[]): string {
  return `No base branch found (${tried.join(", ")}). Name one in the setting dbtS2.modified.baseRef to compare with it.`;
}

export function deleteQuestion(label: string): string {
  return `Delete ${label}? Nothing else in the repository is touched.`;
}

/** Local `2026-12-12 14:02`, or with seconds `2026-12-12 14:02:07`. */
export function dateTimeOf(at: Date, seconds = false): string {
  const two = (n: number) => String(n).padStart(2, "0");
  const date = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())} ${two(at.getHours())}:${two(at.getMinutes())}`;
  return seconds ? `${date}:${two(at.getSeconds())}` : date;
}

/** With seconds: two checkpoints made in one minute must be told apart in the list and in the question to delete one. */
export function checkpointLabel(checkpoint: Pick<Checkpoint, "createdAt">): string {
  return `Checkpoint ${dateTimeOf(new Date(checkpoint.createdAt), true)}`;
}

export const mergeBaseLabel = (ref: string) => `Merge-base with ${ref}`;
export const checkpointId = (checkpoint: Pick<Checkpoint, "ref">) => `checkpoint:${checkpoint.ref}`;

/** `manifest.json of 2026-12-11 09:14`, or that there is none. */
export function describeManifest(modified: Date | undefined): string {
  return modified === undefined ? "no manifest.json" : `manifest.json of ${dateTimeOf(modified)}`;
}

/** The names a run of all the modified nodes selects. */
export function selectionOf(rows: readonly ModifiedRow[]): string[] {
  return rows.filter((row) => row.buildable).map((row) => row.name);
}

/** A file under a folder, both project-relative. */
export function isUnder(file: string, folder: string): boolean {
  const clean = folder.replace(/\\/g, "/").replace(/^\.\//, "").replace(/\/+$/, "");
  if (clean === "" || clean === "." || clean.startsWith("..") || /^([a-zA-Z]:)?\//.test(clean)) return false;
  return file === clean || file.startsWith(`${clean}/`);
}

/** The reasons as the tab words them; the protocol keeps its own. */
const REASON_WORDS: Record<string, string> = { seedData: "seed data", template: "SQL" };

export function reasonText(reason: string): string {
  return REASON_WORDS[reason] ?? reason;
}

export interface SinceOption {
  id: string;
  label: string;
  /** When the checkpoint was made (epoch ms); null for the merge-base. */
  at: number | null;
}

export interface RowView extends ModifiedRow {
  /** The lens of the model's last run: `built · 14:02`. */
  outcome: string | null;
  /** The command lines that the play button of the row runs, for its tooltip. */
  command: string[] | null;
}

/**
 * The rows as the tab draws them: the server's `lastRun` (what the lens of the model's file says, from
 * its record of runs, so no file has to be open) is the outcome, for the first `limit` rows.
 */
export function rowViews(rows: ModifiedRow[], limit: number): RowView[] {
  return rows.map((row, index) => ({ ...row, outcome: index < limit ? (row.lastRun ?? null) : null, command: null }));
}

/** The dbt command lines of a run, or why there are none. */
export interface CommandPreview {
  lines: string[];
  refusal: string | null;
}

/** Which state without rows a notice is: the tab draws an icon and the one next step of each. */
export type NoticeWhy = "noProject" | "noGit" | "noCheckpoint" | "indexing" | "nothing" | "failed";

export type ModifiedBody =
  | { kind: "notice"; text: string; why?: NoticeWhy; detail?: string }
  | { kind: "result"; rows: RowView[]; inChain: RowView[]; notes: ModifiedNote[]; otherFiles: string[] };

export interface ModifiedView {
  project: string | null;
  since: SinceOption[];
  sinceId: string | null;
  /** When the chosen checkpoint was made (epoch ms); null for the merge-base or none. */
  sinceAt: number | null;
  /** `manifest` is the sentence of the tooltip; `manifestAt` the file's time (epoch ms), for the age on the chip. */
  state: { path: string; manifest: string; hasManifest: boolean; manifestAt: number | null };
  mode: ModifiedStateMode;
  verb: ModifiedVerb;
  /** What the primary button runs: Modified (the listed nodes) or Chain. */
  scope: ScopeChoice;
  /** The command lines of that scope, mode and verb; asked for that one only. */
  preview: CommandPreview | null;
  /** Whether the drawer with the command is open. */
  drawer: boolean;
  /** The rows a run of the listed nodes selects. */
  count: number;
  loading: boolean;
  body: ModifiedBody;
}

export type ModifiedHostMessage = { type: "view"; view: ModifiedView };

export type ModifiedWebviewMessage =
  | { type: "ready" }
  | { type: "refresh" }
  | { type: "since"; id: string }
  | { type: "create" }
  | { type: "delete" }
  | { type: "changeState" }
  | { type: "mode"; mode: ModifiedStateMode }
  | { type: "verb"; verb: ModifiedVerb }
  | { type: "runAll" }
  | { type: "runChain" }
  | { type: "runOne"; name: string }
  | { type: "open"; file: string }
  | { type: "go"; to: GoTo }
  | { type: "scope"; scope: ScopeChoice }
  | { type: "drawer"; open: boolean }
  | { type: "copy" };

/** Where the empty states send the user: VS Code's own Open Folder and Source Control. */
export type GoTo = "folder" | "scm";
const GO_TARGETS: readonly GoTo[] = ["folder", "scm"];

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

/** Validates what the webview posts; anything else is dropped. */
export function parseModifiedMessage(raw: unknown): ModifiedWebviewMessage | undefined {
  if (!isRecord(raw) || typeof raw.type !== "string") return undefined;
  switch (raw.type) {
    case "ready":
    case "refresh":
    case "copy":
    case "create":
    case "delete":
    case "changeState":
    case "runAll":
    case "runChain":
      return { type: raw.type };
    case "since":
      return typeof raw.id === "string" ? { type: "since", id: raw.id } : undefined;
    case "mode":
      return MODIFIED_MODES.includes(raw.mode as ModifiedStateMode) ? { type: "mode", mode: raw.mode as ModifiedStateMode } : undefined;
    case "verb":
      return MODIFIED_VERBS.includes(raw.verb as ModifiedVerb) ? { type: "verb", verb: raw.verb as ModifiedVerb } : undefined;
    case "runOne":
      return typeof raw.name === "string" && raw.name !== "" ? { type: "runOne", name: raw.name } : undefined;
    case "scope":
      return SCOPE_CHOICES.includes(raw.scope as ScopeChoice) ? { type: "scope", scope: raw.scope as ScopeChoice } : undefined;
    case "drawer":
      return typeof raw.open === "boolean" ? { type: "drawer", open: raw.open } : undefined;
    case "go":
      return GO_TARGETS.includes(raw.to as GoTo) ? { type: "go", to: raw.to as GoTo } : undefined;
    case "open":
      return typeof raw.file === "string" && raw.file !== "" ? { type: "open", file: raw.file } : undefined;
    default:
      return undefined;
  }
}

/** What the user chose in the tab, kept per workspace. */
export interface Choice {
  sinceId?: string;
  mode: ModifiedStateMode;
  verb: ModifiedVerb;
  scope: ScopeChoice;
  /** The drawer with the command is open. */
  drawer: boolean;
}

/** The tab with a body and nothing else: no project, no checkpoint, nothing to run. */
export function emptyView(choice: Choice, body: ModifiedBody): ModifiedView {
  return {
    project: null,
    since: [],
    sinceId: null,
    sinceAt: null,
    state: { path: DEFAULT_STATE_PATH, manifest: describeManifest(undefined), hasManifest: false, manifestAt: null },
    mode: choice.mode,
    verb: choice.verb,
    scope: choice.scope,
    preview: null,
    drawer: choice.drawer,
    count: 0,
    loading: false,
    body,
  };
}

/** What the tab says when looking at the project failed (git failed, git is missing): the git message, not a tab that loads for good. */
export function failureBody(error: unknown): ModifiedBody {
  const message = error instanceof Error ? error.message : String(error);
  return { kind: "notice", text: message === GIT_MISSING ? GIT_MISSING : `${GIT_FAILED} ${message}`, why: "failed" };
}

/**
 * The mode and verb a run uses: those of the view on screen, whose buttons and command lines the user
 * is looking at, not those of a choice made since that the tab has not caught up with yet.
 */
export function runChoice(shown: Pick<ModifiedView, "mode" | "verb"> | undefined, current: Pick<Choice, "mode" | "verb">): Pick<Choice, "mode" | "verb"> {
  return shown ? { mode: shown.mode, verb: shown.verb } : { mode: current.mode, verb: current.verb };
}

/** The names a run of all the modified nodes selects, from the list on screen. */
export function selectionOfView(view: ModifiedView | undefined): string[] {
  return view?.body.kind === "result" ? selectionOf(view.body.rows) : [];
}

/** The nodes a chain is made of, as the tab knows them: the buildable modified nodes and what lies between them. */
export function chainMembers(rows: readonly ModifiedRow[], inChain: readonly ModifiedRow[]): string[] {
  return [...new Set([...selectionOf(rows), ...selectionOf(inChain)])];
}

/** The same, from the list on screen: what a clone of the chain names. */
export function chainMembersOfView(view: ModifiedView | undefined): string[] {
  return view?.body.kind === "result" ? chainMembers(view.body.rows, view.body.inChain) : [];
}

/** A file the tab listed: only those are opened when the webview asks for one. */
export function isListedFile(view: ModifiedView | undefined, file: string): boolean {
  if (view?.body.kind !== "result") return false;
  const { rows, inChain, notes, otherFiles } = view.body;
  return [...rows, ...inChain].some((row) => row.file === file) || notes.some((note) => note.file === file) || otherFiles.includes(file);
}

// What the tab says in words and numbers: pure, so they are tested.

const DAY_MS = 86_400_000;

/** `just now`, `12 min ago`, `3 h ago`, `yesterday`, `5 days ago`, then the date. */
export function relativeTime(at: number, now: number): string {
  const seconds = Math.floor((now - at) / 1000);
  if (seconds < 60) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.floor((now - at) / DAY_MS);
  if (days <= 1) return "yesterday";
  if (days < 30) return `${days} days ago`;
  return dateTimeOf(new Date(at)).slice(0, 10);
}

/** The state, said once: `artifacts/manifest.json · just now`, or `· missing`. */
export function stateText(state: Pick<ModifiedView["state"], "path" | "hasManifest" | "manifestAt">, now: number): string {
  const age = state.hasManifest && state.manifestAt !== null ? relativeTime(state.manifestAt, now) : "missing";
  return `${state.path.replace(/\/+$/, "")}/manifest.json · ${age}`;
}

/** The manifest is older than the checkpoint the list starts from: Chain and the list can then differ. */
export function manifestOlderThanSince(view: Pick<ModifiedView, "sinceAt" | "state">): boolean {
  return view.state.manifestAt !== null && view.sinceAt !== null && view.state.manifestAt < view.sinceAt;
}

export const verbLabel = (verb: ModifiedVerb): string => verb.charAt(0).toUpperCase() + verb.slice(1);

/** What the primary button does: `Build 2 modified`, `Build chain`; nothing to build says so. */
export function runLabel(verb: ModifiedVerb, scope: ScopeChoice, count: number): string {
  if (scope === "chain") return `${verbLabel(verb)} chain`;
  return count > 0 ? `${verbLabel(verb)} ${count} modified` : `Nothing to ${verb}`;
}

/**
 * The checkpoints as the picker words them: the time for one made today, the date for an older one, the time added when
 * two of a day would read alike. The merge-base keeps its name. The full label is the tooltip.
 */
export function compactSince(options: readonly SinceOption[], now: number): string[] {
  const today = dateTimeOf(new Date(now)).slice(0, 10);
  const short = options.map((option) => {
    if (option.at === null) return option.label;
    const full = dateTimeOf(new Date(option.at), true);
    return `Checkpoint ${full.slice(0, 10) === today ? full.slice(11) : full.slice(0, 10)}`;
  });
  return options.map((option, at) => {
    if (option.at === null || short.filter((text) => text === short[at]).length === 1) return short[at];
    return `Checkpoint ${dateTimeOf(new Date(option.at), true).slice(5)}`;
  });
}

/** `6 changed · 4 to build`; the second part only when some cannot be built. */
export function summaryText(changed: number, buildable: number): string {
  return buildable === changed ? `${changed} changed` : `${changed} changed · ${buildable} to build`;
}

/** A project-relative file as its folder (with the trailing slash) and its name. */
export function fileParts(file: string): { dir: string; base: string } {
  const cut = file.lastIndexOf("/");
  return cut < 0 ? { dir: "", base: file } : { dir: file.slice(0, cut + 1), base: file.slice(cut + 1) };
}

export type ReasonTone = "add" | "remove" | "neutral";

export function reasonTone(reason: string): ReasonTone {
  return reason === "added" ? "add" : reason === "deleted" ? "remove" : "neutral";
}

/** `macro upper_status` as the word and the name, so the pill can set the name apart. */
export function reasonParts(reason: string): { word: string; name: string } {
  const match = /^(macro)\s+(.+)$/.exec(reason);
  return match ? { word: match[1], name: match[2] } : { word: reasonText(reason), name: "" };
}

export type OutcomeTone = "ok" | "warn" | "fail";

export interface Outcome {
  tone: OutcomeTone;
  /** `built`, `failed`, `skipped`: the lens's sentence in one word. */
  word: string;
  /** The time of day the run ended, as the lens says it. */
  time: string;
  /** The file was saved after the run: the result may no longer hold. */
  stale: boolean;
  /** The whole lens, for the tooltip. */
  full: string;
}

/** The lens of a model's last run (`built in 1.2 s · 14:02 · changed since`) as a status, a word and a time. */
export function readOutcome(lens: string | null): Outcome | null {
  if (lens === null || lens.trim() === "") return null;
  const parts = lens.split(" · ").map((part) => part.trim());
  const stale = parts[parts.length - 1] === "changed since";
  if (stale) parts.pop();
  const time = parts.length > 1 && /^\d{1,2}:\d{2}/.test(parts[parts.length - 1]) ? (parts.pop() as string) : "";
  const said = parts.join(" · ");
  let tone: OutcomeTone = "ok";
  let word = said.split(/[ ,:]/)[0] || said;
  if (/^skipped/.test(said)) {
    tone = "warn";
    word = "skipped";
  } else if (/failed/.test(said)) {
    tone = "fail";
    word = "failed";
  } else if (/warning/.test(said)) {
    tone = "warn";
    word = "warning";
  } else if (/^not rebuilt/.test(said)) word = "reused";
  else if (/passed/.test(said)) word = "passed";
  return { tone, word, time, stale, full: lens };
}

export type CommandRole = "bin" | "verb" | "flag" | "select" | "arg" | "space";

export interface CommandToken {
  text: string;
  role: CommandRole;
}

const SELECTING_FLAGS = new Set(["--select", "-s", "--exclude", "--selector"]);

/** A dbt command line cut for colouring: what it selects stands out, the flags and their values recede. */
export function tokenizeCommand(line: string): CommandToken[] {
  const tokens: CommandToken[] = [];
  let leading = 0;
  let selecting = false;
  let flagged = false;
  for (const part of line.split(/(\s+)/)) {
    if (part === "") continue;
    if (/^\s+$/.test(part)) tokens.push({ text: part, role: "space" });
    else if (part.startsWith("-")) {
      flagged = true;
      selecting = SELECTING_FLAGS.has(part);
      tokens.push({ text: part, role: "flag" });
    } else if (!flagged && leading < 2) tokens.push({ text: part, role: leading++ === 0 ? "bin" : "verb" });
    else tokens.push({ text: part, role: selecting ? "select" : "arg" });
  }
  return tokens;
}
