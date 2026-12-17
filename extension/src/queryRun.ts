// One query of the Results panel: its request to the server and its token, and what the panel shows of it, from the run to its end.

import * as crypto from "node:crypto";
import * as path from "node:path";
import * as vscode from "vscode";
import { noLineageOf } from "./bridge";
import type { AcceptedTarget } from "./generated/AcceptedTarget";
import type { CloseQueryParams } from "./generated/CloseQueryParams";
import type { KeepQueryAliveParams } from "./generated/KeepQueryAliveParams";
import { CLOSE_QUERY, KEEP_QUERY_ALIVE, PREVIEW_ROWS, RUN_SCRATCH, RUN_SCRATCH_FILE } from "./generated/methods";
import type { PreviewParams } from "./generated/PreviewParams";
import type { PreviewResult } from "./generated/PreviewResult";
import type { PreviewScope } from "./generated/PreviewScope";
import type { RenderVariantName } from "./generated/RenderVariantName";
import type { ScratchFileRunParams } from "./generated/ScratchFileRunParams";
import type { ScratchRunEnd } from "./generated/ScratchRunEnd";
import type { ScratchRunParams } from "./generated/ScratchRunParams";
import type { ScratchRunStep } from "./generated/ScratchRunStep";
import type { TextRange } from "./generated/TextRange";
import { NOT_LIVE } from "./liveText";
import type { ProjectServer } from "./projects";
import { endStateOf, stopsAtOf, type Listed, type QueryState, type QueryTab } from "./queries";
import { errorText } from "./reportDocuments";
import type { ResultsView } from "./results";
import { ScratchRun, statementAt } from "./scratchRun";

/** A model or CTE previewed, the statement at a cursor of a scratch file run, or what is selected of it (the file when nothing is). */
export type Scope = PreviewScope | { kind: "scratch"; line: number; character: number } | { kind: "scratchFile"; selections: TextRange[] };

export interface Preview {
  server: ProjectServer;
  uri: vscode.Uri;
  scope: Scope;
  variant?: RenderVariantName;
}

/** A scratch statement's target when it is not the editor's, and where the user said yes to connecting. */
export interface RunOn {
  name: string;
  accepted: AcceptedTarget;
}

export const isScratch = (scope: Scope) => scope.kind === "scratch" || scope.kind === "scratchFile";

export function modelName(uri: vscode.Uri): string {
  return path.basename(uri.fsPath, ".sql");
}

function describe(preview: Preview, runOn: string | undefined): string {
  const model = modelName(preview.uri);
  switch (preview.scope.kind) {
    case "model":
      return `Previewing ${model}…`;
    case "cte":
      return `Previewing ${preview.scope.name} in ${model}…`;
    case "at":
      return `Previewing the CTE at line ${preview.scope.position.line + 1} of ${model}…`;
    case "scratch":
      return `Running line ${preview.scope.line + 1} of ${path.basename(preview.uri.path)}${runOn ? ` on ${runOn}` : ""}…`;
    case "scratchFile":
      return `Running ${path.basename(preview.uri.path)}${runOn ? ` on ${runOn}` : ""}…`;
  }
}

/** `dbtS2.live.timeoutSeconds` of the project, 1 to 600 as the server takes it. */
export function timeoutSeconds(server: ProjectServer): number {
  const value = vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<number>("live.timeoutSeconds") ?? 60;
  return Math.min(600, Math.max(1, Math.round(value)));
}

function fallbackTarget(server: ProjectServer): string {
  return (vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("live.fallbackTarget") ?? "").trim();
}

/** What a query asks of the panel that holds it. */
export interface RunHost {
  /** The panel's one row limit. */
  rowLimit(): number;
  /** The request counts as in progress for its project until it settles: a restart of the server waits for it. */
  around<R>(project: string, send: () => Promise<R>): Promise<R>;
  /** A number no other run has had: Cancel in the webview knows the run it was chosen in by it. */
  nextRun(): number;
  isSelected(run: QueryRun): boolean;
  /** What the query shows, or how it stands, changed. */
  changed(run: QueryRun): void;
  /** The scope the run previewed is known now: another entry of it may be the same query run before. */
  resolved(run: QueryRun): void;
}

export class QueryRun implements Listed {
  key: string | undefined;
  view: ResultsView = { kind: "idle", live: false };
  /** The result the actions on a result act on, with the project it was asked of. */
  shown: { server: ProjectServer; result: PreviewResult } | undefined;
  /** The run of a selection or a file that the panel shows. */
  scratchRun: ScratchRun | undefined;
  /** The file of a run of a selection changed since it ran: its ranges no longer fit, so it is not rerun. */
  fileChanged = false;
  /** No time limit while it runs, and how its next run starts. */
  keepAlive = false;
  /** It ended while another query was open and has not been opened since. */
  unseen = false;
  /** The statement of a run that the editor marks while this query is open. */
  mark: TextRange | undefined;
  startedAt = 0;
  /** When the query last stopped running, or was last shown without a request: the oldest of these goes first when the panel is full. */
  endedAt = 0;
  /** The number of the newest run; 0 before the first. */
  ticket = 0;
  /** The limit the newest run has, or the one it would start with. */
  timeoutSeconds: number;
  /** Names the newest request to the server: in keepQueryAlive, closeQuery and the rows it keeps. */
  private token: string | undefined;
  private cancelSource: vscode.CancellationTokenSource | undefined;
  /** Settles when the newest request is answered, which is when its lane is free. Never rejects. */
  private settled: Promise<void> = Promise.resolve();
  /** When the time limit last began to count: the run's start, or the moment Keep alive was switched off. */
  private limitSetAt = 0;
  private closed = false;

  constructor(
    readonly id: string,
    public preview: Preview,
    private readonly host: RunHost,
  ) {
    this.timeoutSeconds = timeoutSeconds(preview.server);
  }

  /** The request goes on, or waits for the one it replaces to end. */
  get running(): boolean {
    return this.cancelSource !== undefined;
  }

  get state(): QueryState {
    return this.running ? "running" : endStateOf(this.view);
  }

  /** The tab's name before it is told apart from the others. */
  get title(): string {
    const { uri, scope } = this.preview;
    switch (scope.kind) {
      case "cte":
        return `${modelName(uri)}.${scope.name}`;
      case "scratch":
        return `${path.basename(uri.path)}:${scope.line + 1}`;
      case "scratchFile":
        return path.basename(uri.path);
      default:
        return modelName(uri);
    }
  }

  /** When the time limit will stop the query, as the host knows it. */
  get stopsAt(): number | null {
    return stopsAtOf({ running: this.running, keepAlive: this.keepAlive, limitSetAt: this.limitSetAt, statementSince: this.scratchRun?.runningSince, timeoutSeconds: this.timeoutSeconds });
  }

  tab(title: string): QueryTab {
    const run = this.view.kind === "run" ? this.view.run : undefined;
    return {
      id: this.id,
      title,
      state: this.state,
      startedAt: this.startedAt,
      statements: run?.entries.length ?? 0,
      at: run && run.elapsedMs === undefined ? statementAt(run.entries) : 0,
      keepAlive: this.keepAlive,
      unseen: this.unseen,
    };
  }

  /** The panel shows this instead: the server was not asked. */
  show(view: ResultsView): void {
    this.view = view;
    if (!this.running) this.endedAt = Date.now();
    this.host.changed(this);
  }

  /** What went wrong before or while the server was asked; an offline server is its own screen. */
  fail(error: unknown): void {
    const message = noLineageOf(error)?.message ?? errorText(error);
    this.show(message.includes(NOT_LIVE) ? { kind: "offline", message: NOT_LIVE } : { kind: "error", message });
  }

  /**
   * Runs `preview`. A run that still goes on is cancelled, and the new request waits until the server has answered the old
   * one: its lane is free only then. Its token is forgotten, and the new request has a token of its own.
   */
  start(preview: Preview, on: RunOn | undefined): Promise<void> {
    const previous = this.settled;
    this.cancelSource?.cancel();
    this.forget();
    this.preview = preview;
    const ticket = (this.ticket = this.host.nextRun());
    const cancel = (this.cancelSource = new vscode.CancellationTokenSource());
    const token = (this.token = crypto.randomUUID());
    this.scratchRun = undefined;
    this.fileChanged = false;
    this.mark = undefined;
    this.timeoutSeconds = timeoutSeconds(preview.server);
    this.startedAt = this.limitSetAt = Date.now();
    this.show({ kind: "running", what: describe(preview, on?.name), startedAt: this.startedAt });
    const done = (async () => {
      await previous;
      if (!this.current(ticket)) {
        this.release(ticket, cancel);
        return;
      }
      this.limitSetAt = Date.now();
      await this.send(preview, ticket, cancel, token, on);
    })();
    this.settled = done;
    return done;
  }

  cancel(): void {
    this.cancelSource?.cancel();
  }

  /** Keep alive on lifts the time limit of a query that runs; off counts the limit from now. For one that ended it is how its next run starts. */
  setKeepAlive(on: boolean): void {
    if (on === this.keepAlive) return;
    this.keepAlive = on;
    if (this.running && this.token) {
      this.timeoutSeconds = timeoutSeconds(this.preview.server);
      this.limitSetAt = Date.now();
      const params: KeepQueryAliveParams = { queryToken: this.token, keepAlive: on, timeoutSeconds: this.timeoutSeconds };
      this.preview.server.notify(KEEP_QUERY_ALIVE, params);
    }
    this.host.changed(this);
  }

  /** The user chose an entry of the strip: the run shows it. Returns where its statement is in the file, when that is still known. */
  openEntry(index: number): TextRange | undefined {
    const run = this.scratchRun;
    if (!run) return undefined;
    run.choose(index);
    this.showRun(this.preview.server);
    this.mark = run.rangeOf(run.open);
    return this.mark;
  }

  /** The query's file was edited. True when a run of a selection can no longer be run again as it was. */
  documentChanged(edited: boolean): boolean {
    this.mark = undefined;
    if (!edited) return false;
    this.scratchRun?.fileChanged();
    const selected = this.preview.scope.kind === "scratchFile" && this.preview.scope.selections.length > 0;
    if (!selected || this.fileChanged) return false;
    this.fileChanged = true;
    return true;
  }

  /** The panel lets go of the query: it is cancelled, and the server forgets its rows. */
  close(): void {
    this.closed = true;
    this.cancelSource?.cancel();
    this.forget();
  }

  dispose(): void {
    this.cancelSource?.dispose();
  }

  /** Tells the server that the rows of the token are not needed any more; a query that runs is cancelled with it. */
  private forget(): void {
    if (!this.token) return;
    const params: CloseQueryParams = { queryToken: this.token };
    this.preview.server.notify(CLOSE_QUERY, params);
    this.token = undefined;
  }

  /** A run of this number is the newest and the query is still in the panel. */
  private current(ticket: number): boolean {
    return !this.closed && ticket === this.ticket;
  }

  /**
   * The request of this run ended: the query stops running, unless a newer run has taken over. A query that ends while
   * another is open says so in its tab. True when the answer is still the one to show.
   */
  private release(ticket: number, cancel: vscode.CancellationTokenSource): boolean {
    if (this.cancelSource === cancel) this.cancelSource = undefined;
    cancel.dispose();
    const current = this.current(ticket);
    if (current && !this.host.isSelected(this)) this.unseen = true;
    return current;
  }

  private async send(preview: Preview, ticket: number, cancel: vscode.CancellationTokenSource, token: string, on: RunOn | undefined): Promise<void> {
    const { server } = preview;
    if (preview.scope.kind === "scratchFile") return this.sendFile(preview, preview.scope.selections, ticket, cancel, token, on);
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === preview.uri.toString());
    const outcome = await this.host
      .around(server.projectDir, () => this.ask(preview, document, cancel.token, token, on))
      .then((result) => ({ result }), (error: unknown) => ({ error }));
    if (!this.release(ticket, cancel)) return;
    if ("error" in outcome) return this.fail(outcome.error);
    const { result } = outcome;
    if (!isScratch(preview.scope)) {
      // The cursor named a CTE, or none: a rerun asks for what was found, and an entry of the same scope is this one.
      this.preview = { ...this.preview, scope: result.cte ? { kind: "cte", name: result.cte } : { kind: "model" } };
      this.host.resolved(this);
    }
    this.shown = { server, result };
    this.show({ kind: "result", result });
  }

  /** The statements of a selection or a file: the panel follows them as the server tells each one. */
  private async sendFile(preview: Preview, selections: TextRange[], ticket: number, cancel: vscode.CancellationTokenSource, token: string, on: RunOn | undefined): Promise<void> {
    const { server, uri } = preview;
    const progressToken = crypto.randomUUID();
    const listener = server.onDidProgressRun((progress) => {
      if (progress.progressToken === progressToken && this.current(ticket)) this.onProgress(server, progress.step);
    });
    const params: ScratchFileRunParams = {
      textDocument: { uri: uri.toString() },
      selections,
      rowLimit: this.host.rowLimit(),
      timeoutSeconds: this.timeoutSeconds,
      progressToken,
      queryToken: token,
      keepAlive: this.keepAlive,
    };
    if (on) {
      params.target = on.name;
      params.accepted = on.accepted;
    }
    const outcome = await this.host
      .around(server.projectDir, () => server.request<ScratchRunEnd>(RUN_SCRATCH_FILE, params, cancel.token))
      .then((end) => ({ end }), (error: unknown) => ({ error }));
    listener.dispose();
    if (!this.release(ticket, cancel)) return;
    if ("error" in outcome) {
      this.scratchRun = undefined;
      return this.fail(outcome.error);
    }
    this.scratchRun?.end(outcome.end);
    this.showRun(server);
  }

  private onProgress(server: ProjectServer, step: ScratchRunStep): void {
    if (step.kind === "planned") this.scratchRun = new ScratchRun(step.file, step.target, step.statements);
    else this.scratchRun?.apply(step, Date.now());
    this.showRun(server);
  }

  /** What the panel shows of the run, and what the actions on a result act on. */
  private showRun(server: ProjectServer): void {
    const run = this.scratchRun;
    if (!run) return;
    const result = run.resultOf(run.open);
    this.shown = result ? { server, result } : undefined;
    this.show(run.view(Date.now()));
  }

  /** `on`: for a scratch statement, the target it runs on when that is not the editor's. */
  private ask(preview: Preview, document: vscode.TextDocument | undefined, token: vscode.CancellationToken, queryToken: string, on: RunOn | undefined): Promise<PreviewResult> {
    const { server, scope } = preview;
    const uri = preview.uri.toString();
    const common = { rowLimit: this.host.rowLimit(), timeoutSeconds: this.timeoutSeconds, queryToken, keepAlive: this.keepAlive };
    if (scope.kind === "scratchFile") throw new Error("A run of several statements goes through sendFile.");
    if (scope.kind === "scratch") {
      const params: ScratchRunParams = { textDocument: { uri }, line: scope.line, character: scope.character, ...common };
      if (on) {
        params.target = on.name;
        params.accepted = on.accepted;
      }
      return server.request<PreviewResult>(RUN_SCRATCH, params, token);
    }
    const params: PreviewParams = { textDocument: { uri }, scope, ...common, unsaved: document?.isDirty ?? false };
    const fallback = fallbackTarget(server);
    if (fallback) params.fallbackTarget = fallback;
    if (preview.variant) params.variant = preview.variant;
    return server.request<PreviewResult>(PREVIEW_ROWS, params, token);
  }
}
