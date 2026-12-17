// The queries of the Results panel: which entry a run goes into, how many are kept, and the words of their tabs.
// Shared by both bundles: no `vscode` import here.

import type { PreviewOutcome } from "./generated/PreviewOutcome";
import { elapsedText, type ResultsView } from "./results";

/** The most queries the panel keeps; the one that ended longest ago goes first. */
export const MAX_QUERIES = 8;

/** How a query stands: it runs, it ended one way or another, or it never got as far as the server. */
export type QueryState = "running" | "done" | "failed" | "cancelled" | "timedOut" | "notSent" | "stopped" | "offline";

/** What the webview shows of one query in the row of tabs; its rows stay with the host. */
export interface QueryTab {
  /** Issued by the host: the webview only hands it back. */
  id: string;
  /** Its name, told apart from the other tabs of the same name. */
  title: string;
  state: QueryState;
  /** When its run started: a running tab counts from it. */
  startedAt: number;
  /** The statements of a run of two or more; 0 for a single statement. */
  statements: number;
  /** While such a run goes on: the statement it is at, from 1. */
  at: number;
  keepAlive: boolean;
  /** It ended while another query was open, and nobody has opened it since. */
  unseen: boolean;
}

/** The row of tabs and the time limit of the open query, as the host sends them with each view. */
export interface QueriesView {
  tabs: QueryTab[];
  /** The id of the open tab; none while the panel holds no query. */
  selected: string | null;
  /** Of the open query: no time limit while it runs, and the way its next run starts. */
  keepAlive: boolean;
  /** `dbtS2.live.timeoutSeconds`, as the open query has it. */
  timeoutSeconds: number;
  /** When the time limit stops the open query, as epoch milliseconds; none when it runs without a limit or does not run. */
  stopsAt: number | null;
}

export const NO_QUERIES: QueriesView = { tabs: [], selected: null, keepAlive: false, timeoutSeconds: 60, stopsAt: null };

// Entries

/** What the list needs to know of an entry. */
export interface Listed {
  readonly id: string;
  /** What a new run of the same thing looks for; none: no run reuses it. */
  key: string | undefined;
  /** Its request is on its way or waits for the old one to end: it never leaves the list by itself. */
  readonly running: boolean;
  /** When it last stopped running, as epoch milliseconds. */
  readonly endedAt: number;
}

/** A model or CTE preview restarts the entry of its scope; a scratch run takes the file's entry only when that has ended. */
export type RunKind = "preview" | "scratch";

/** The scopes of a run, as far as the entry rules need them. */
export type ScopeOfRun = { kind: "model" | "at" | "scratch" | "scratchFile" } | { kind: "cte"; name: string };

export const kindOfRun = (scope: ScopeOfRun): RunKind => (scope.kind === "scratch" || scope.kind === "scratchFile" ? "scratch" : "preview");

/**
 * What a run looks for among the entries: the project, the file and the scope of a preview (the model, or a CTE by
 * name), or the file of scratch SQL. The CTE at a cursor has no key until the server says which CTE it is.
 */
export function entryKey(project: string, uri: string, scope: ScopeOfRun): string | undefined {
  switch (scope.kind) {
    case "model":
      return JSON.stringify([project, uri, "model"]);
    case "cte":
      return JSON.stringify([project, uri, "cte", scope.name]);
    case "scratch":
    case "scratchFile":
      return JSON.stringify([project, uri, "scratch"]);
    case "at":
      return undefined;
  }
}

/** The entries in the order they were made, which one is open, and the rules for which a run goes into. */
export class QueryList<T extends Listed> {
  private items: T[] = [];
  private openId: string | null = null;

  constructor(private readonly max = MAX_QUERIES) {}

  get all(): readonly T[] {
    return this.items;
  }

  get selected(): T | undefined {
    return this.items.find((entry) => entry.id === this.openId);
  }

  get runningCount(): number {
    return this.items.filter((entry) => entry.running).length;
  }

  find(id: string): T | undefined {
    return this.items.find((entry) => entry.id === id);
  }

  /**
   * The entry a run of `key` goes into. A preview restarts the entry of its scope, running or not; a scratch run takes
   * the newest entry of its file that has ended, and a file whose entry still runs gets a second one.
   */
  reusable(key: string | undefined, kind: RunKind): T | undefined {
    if (key === undefined) return undefined;
    if (kind === "preview") return this.items.find((entry) => entry.key === key);
    return [...this.items].reverse().find((entry) => entry.key === key && !entry.running);
  }

  /**
   * Appends the entry. Past the cap the entry that ended longest ago goes, the first of them when several ended together;
   * a running one never does. Returns those that went.
   */
  add(entry: T): T[] {
    this.items.push(entry);
    const gone: T[] = [];
    while (this.items.length > this.max) {
      const oldest = this.items.filter((each) => each !== entry && !each.running).reduce<T | undefined>((best, each) => (best === undefined || each.endedAt < best.endedAt ? each : best), undefined);
      if (!oldest) break;
      this.items.splice(this.items.indexOf(oldest), 1);
      gone.push(oldest);
    }
    if (this.openId !== null && !this.find(this.openId)) this.openId = entry.id;
    return gone;
  }

  /** False for an id the list does not hold. */
  select(id: string): boolean {
    if (!this.find(id)) return false;
    this.openId = id;
    return true;
  }

  /** Removes the entry. When it was the open one, its neighbour opens: the next, else the one before; none, when it was the last. */
  close(id: string): T | undefined {
    const at = this.items.findIndex((entry) => entry.id === id);
    if (at < 0) return undefined;
    const [closed] = this.items.splice(at, 1);
    if (this.openId === id) this.openId = (this.items[at] ?? this.items[at - 1])?.id ?? null;
    return closed;
  }

  /**
   * The entry now stands for `key`. Another entry of that key is the same scope run before: it goes, and this one takes
   * its place in the row. Returns those that went.
   */
  rekey(entry: T, key: string | undefined): T[] {
    entry.key = key;
    if (key === undefined) return [];
    const same = this.items.filter((each) => each !== entry && each.key === key);
    if (same.length === 0) return [];
    const first = this.items.indexOf(same[0]);
    const before = this.items.slice(0, first).filter((each) => each !== entry).length;
    const kept = this.items.filter((each) => each !== entry && !same.includes(each));
    kept.splice(before, 0, entry);
    if (this.openId !== null && same.some((each) => each.id === this.openId)) this.openId = entry.id;
    this.items = kept;
    return same;
  }
}

// What a query ended as

export function queryStateOf(outcome: PreviewOutcome): QueryState {
  switch (outcome) {
    case "rows":
      return "done";
    case "cancelled":
      return "cancelled";
    case "timedOut":
      return "timedOut";
    case "notSent":
    case "tableMissing":
      return "notSent";
    case "notRun":
      return "stopped";
    default:
      return "failed";
  }
}

/** How the query ended, from what the panel shows of it; a run of several statements by the worst of them. */
export function endStateOf(view: ResultsView): QueryState {
  switch (view.kind) {
    case "result":
      return queryStateOf(view.result.outcome);
    case "run": {
      const states = view.run.entries.map((entry) => entry.state);
      for (const [state, ended] of [["failed", "failed"], ["cancelled", "cancelled"], ["notSent", "notSent"], ["notRun", "stopped"]] as const) {
        if (states.includes(state)) return ended;
      }
      return "done";
    }
    case "running":
      return "running";
    case "offline":
      return "offline";
    case "error":
      return "failed";
    case "idle":
      return "done";
  }
}

// Words

const STATE_WORDS: Record<QueryState, string> = {
  running: "running",
  done: "done",
  failed: "failed",
  cancelled: "cancelled",
  timedOut: "timed out",
  notSent: "not sent",
  stopped: "stopped early",
  offline: "offline",
};

/** `done`, `failed`, `timed out`: the word a tab ends with. */
export const stateWord = (state: QueryState): string => STATE_WORDS[state];

/** The state in the quick pick and the tooltip: the word, and that the query runs without a time limit. */
export function stateText(tab: Pick<QueryTab, "state" | "keepAlive">): string {
  return tab.state === "running" && tab.keepAlive ? "running, kept alive" : stateWord(tab.state);
}

/**
 * What a tab says: `stg_orders · 12 s` while it runs, `checks.sql · 3 of 6 · 1 min 05 s` for a run of statements, and
 * once it ended `orders · failed` or `checks.sql · 6 statements · done`.
 */
export function tabLabel(tab: QueryTab, now: number): string {
  const parts = [tab.title];
  if (tab.state === "running") {
    if (tab.statements > 1) parts.push(`${tab.at} of ${tab.statements}`);
    parts.push(elapsedText(now - tab.startedAt));
  } else {
    if (tab.statements > 1) parts.push(`${tab.statements} statements`);
    parts.push(stateWord(tab.state));
  }
  return parts.join(" · ");
}

/** The tooltip of a tab: its name and how it stands, without the seconds that tick. */
export const tabTooltip = (tab: QueryTab): string => `${tab.title}: ${stateText(tab)}`;

/** What a screen reader says of a tab. */
export function tabSpoken(index: number, total: number, tab: QueryTab): string {
  return `Query ${index + 1} of ${total}, ${tab.title}: ${stateText(tab)}${tab.unseen ? ", not looked at since it ended" : ""}`;
}

/** The name of the button that closes a tab; a query that runs is cancelled first. */
export const closeLabel = (tab: Pick<QueryTab, "title" | "state">): string =>
  tab.state === "running" ? `Cancel and close ${tab.title}` : `Close ${tab.title}`;

/** The names of tabs with their repeats numbered: the second `checks.sql` is `checks.sql (2)`. */
export function uniqueTitles(titles: readonly string[]): string[] {
  const seen = new Map<string, number>();
  return titles.map((title) => {
    const n = (seen.get(title) ?? 0) + 1;
    seen.set(title, n);
    return n === 1 ? title : `${title} (${n})`;
  });
}

/** The quick pick of Show Running Queries: the tab as the label, how it stands as the description. */
export function queryPickItems(tabs: readonly QueryTab[], now: number): { label: string; description: string; id: string }[] {
  return tabs.map((tab) => ({ label: tabLabel(tab, now), description: stateText(tab), id: tab.id }));
}

export const NO_QUERIES_MESSAGE = "dbt S2 has no queries to show yet. Preview a model or run scratch SQL, and it is listed here.";

/** Cancel Running Query acts on the open query: said when that one has ended and another still runs. */
export const NOT_THE_SELECTED = "The query in the Results panel is not running. Show Running Queries lets you pick one that is.";

/** The title of the Keep alive switch. */
export const keepAliveTitle = (timeoutSeconds: number): string =>
  `Not stopped at the time limit (${timeoutSeconds} s). It runs until it ends, you cancel it, or dbt S2 goes offline.`;

export const RUN_WITHOUT_LIMIT = "Run again without the time limit";

/**
 * When the time limit stops a query that runs, as epoch milliseconds; none when it is kept alive or does not run. The
 * limit counts from the later of two moments: the one it was last set (the run's start, or the switch that turned Keep
 * alive off) and the start of the statement that runs, since a run of statements gives each its own limit.
 */
export function stopsAtOf(query: { running: boolean; keepAlive: boolean; limitSetAt: number; statementSince: number | undefined; timeoutSeconds: number }): number | null {
  if (!query.running || query.keepAlive) return null;
  return Math.max(query.limitSetAt, query.statementSince ?? 0) + query.timeoutSeconds * 1000;
}

/** What the running line says of the time limit. */
export type LimitNote = { keptAlive: true } | { keptAlive: false; stopsAtMs: number };

/**
 * The note for a running line that counts from `startedAt`. A query that was switched off in the middle stops its
 * limit after the switch, so the moment is the one the host worked out, not the start plus the limit.
 */
export function limitNote(queries: Pick<QueriesView, "keepAlive" | "stopsAt">, startedAt: number): LimitNote | undefined {
  if (queries.keepAlive) return { keptAlive: true };
  return queries.stopsAt === null ? undefined : { keptAlive: false, stopsAtMs: queries.stopsAt - startedAt };
}
