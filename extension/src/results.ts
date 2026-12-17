// The Results panel: messages between host and webview, and how cells read and copy.
// Shared by both bundles: no `vscode` import here. Cells stay text: a number is never parsed.

import type { CellKind } from "./generated/CellKind";
import type { PreviewOutcome } from "./generated/PreviewOutcome";
import type { PreviewResult } from "./generated/PreviewResult";
import type { RenderVariantName } from "./generated/RenderVariantName";
import type { ResultCell } from "./generated/ResultCell";
import type { ResultColumn } from "./generated/ResultColumn";
import type { ResultPage } from "./generated/ResultPage";
import type { LimitNote, QueriesView } from "./queries";
import type { RunView } from "./scratchRun";

export const ROW_LIMITS = [50, 200, 1000, 5000] as const;

/** How a binary value is shown: `0x48656c6c6f`, or the bytes read as UTF-8. */
export type BinaryFormat = "hex" | "text";

/** `dbtS2.live.binaryFormat`; anything else is hex. */
export function readBinaryFormat(value: unknown): BinaryFormat {
  return value === "text" ? "text" : "hex";
}

/** The title of the disabled Rerun of a run of a selection. */
export const RERUN_FILE_CHANGED = "The file changed since this run. Press Shift+Enter to run again.";

export type ResultsView =
  | { kind: "idle"; live: boolean }
  | { kind: "offline"; message: string }
  | { kind: "running"; what: string; startedAt: number }
  | { kind: "result"; result: PreviewResult }
  /** Two statements or more: the strip and the result of the open one. */
  | { kind: "run"; run: RunView }
  | { kind: "error"; message: string };

export type ResultsHostMessage =
  /**
   * The open query's view. `fileChanged`: the file of a run of a selection changed since it ran, so it cannot be run again
   * as it was. `run`: the run the view belongs to, so that Cancel knows the run it was chosen in. `queries`: the row of tabs.
   */
  | { type: "view"; view: ResultsView; rowLimit: number; fileChanged: boolean; run: number; binaryFormat: BinaryFormat; queries: QueriesView }
  /** Another query than the open one changed: only the row of tabs is sent again, not the rows of the open query. */
  | { type: "queries"; queries: QueriesView }
  | { type: "cellText"; resultId: number; row: number; column: number; text: string | null; error?: string };

/** A view of a run or statement that still goes on. */
export const goesOn = (view: ResultsView) => view.kind === "running" || (view.kind === "run" && view.run.elapsedMs === undefined);

/** Cancel reads "Cancelling…" from the click until the run it was chosen in has ended; a newer run starts with Cancel. */
export function isCancelling(cancelledRun: number | undefined, shown: { view: ResultsView; run: number }): boolean {
  return cancelledRun === shown.run && goesOn(shown.view);
}

export type ResultsWebviewMessage =
  | { type: "ready" }
  | { type: "rerun" }
  | { type: "cancel" }
  | { type: "goLive" }
  | { type: "openSql" }
  | { type: "bookmark" }
  | { type: "rowLimit"; rowLimit: number }
  | { type: "variant"; variant: RenderVariantName }
  | { type: "copy"; text: string; what: string }
  /** `textColumns`: the binary columns shown as text, by index. */
  | { type: "saveCsv"; textColumns: number[] }
  | { type: "trace"; column: number }
  | { type: "cellText"; resultId: number; row: number; column: number }
  | { type: "openEntry"; index: number }
  /** `id`: a tab the host issued; the host acts on no other. */
  | { type: "selectQuery"; id: string }
  | { type: "closeQuery"; id: string }
  /** The Keep alive switch of the open query. */
  | { type: "keepAlive"; on: boolean }
  /** Run again without the time limit: Keep alive on, and the open query runs again. */
  | { type: "rerunKeptAlive" };

const isIndex = (value: unknown): value is number => typeof value === "number" && Number.isInteger(value) && value >= 0;

const isQueryId = (value: unknown): value is string => typeof value === "string" && value.length > 0 && value.length <= 64;

/** Validates what the webview posts; anything else is dropped. */
export function parseResultsMessage(raw: unknown): ResultsWebviewMessage | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const msg = raw as Record<string, unknown>;
  switch (msg.type) {
    case "ready":
    case "rerun":
    case "cancel":
    case "goLive":
    case "openSql":
    case "bookmark":
    case "rerunKeptAlive":
      return { type: msg.type };
    case "selectQuery":
    case "closeQuery":
      return isQueryId(msg.id) ? { type: msg.type, id: msg.id } : undefined;
    case "keepAlive":
      return typeof msg.on === "boolean" ? { type: "keepAlive", on: msg.on } : undefined;
    case "saveCsv":
      return { type: "saveCsv", textColumns: Array.isArray(msg.textColumns) ? msg.textColumns.filter(isIndex) : [] };
    case "rowLimit":
      return ROW_LIMITS.includes(msg.rowLimit as (typeof ROW_LIMITS)[number]) ? { type: "rowLimit", rowLimit: msg.rowLimit as number } : undefined;
    case "variant":
      return msg.variant === "normal" || msg.variant === "fullRefresh" ? { type: "variant", variant: msg.variant } : undefined;
    case "copy":
      return typeof msg.text === "string" && typeof msg.what === "string" ? { type: "copy", text: msg.text, what: msg.what } : undefined;
    case "trace":
      return isIndex(msg.column) ? { type: "trace", column: msg.column } : undefined;
    case "openEntry":
      return isIndex(msg.index) ? { type: "openEntry", index: msg.index } : undefined;
    case "cellText":
      return isIndex(msg.resultId) && isIndex(msg.row) && isIndex(msg.column)
        ? { type: "cellText", resultId: msg.resultId, row: msg.row, column: msg.column }
        : undefined;
    default:
      return undefined;
  }
}

/** Hands out tickets; only the newest one's answer is shown. */
export class Latest {
  private current = 0;
  begin(): number {
    return ++this.current;
  }
  isCurrent(ticket: number): boolean {
    return ticket === this.current;
  }
}

export const VARIANT_LABELS: Record<RenderVariantName, string> = { normal: "incremental run", fullRefresh: "full refresh" };

/** The line above the grid: the server's header as it is. */
export function panelHeader(view: ResultsView): string {
  switch (view.kind) {
    case "result":
      return view.result.header;
    case "running":
      return view.what;
    default:
      return "";
  }
}

export function previewHint(mac: boolean): string {
  return `${mac ? "Cmd+Enter" : "Ctrl+Enter"} or Alt+Enter previews the model in the editor, Alt+Shift+Enter the CTE at the cursor.`;
}
/** Above an empty grid when the incremental run was previewed. */
export function incrementalEmptyText(model: string): string {
  return `This is what the next incremental run would add to ${model}. Preview the full refresh to see the whole model.`;
}

export function isEmptyIncremental(result: Pick<PreviewResult, "variant" | "variants" | "page">): boolean {
  return result.variant === "normal" && result.variants.includes("fullRefresh") && result.page !== null && result.page.rows.length === 0;
}

/**
 * The running line: Cancel shows at once, before the server confirms it. `limit`: what the time limit does to the query,
 * `stops at 60 s` (counted from the start of the line) or `kept alive`; not said while it is cancelled.
 */
export function runningText(cancelling: boolean, elapsedMs: number, limit?: LimitNote): string {
  const line = `${cancelling ? "Cancelling…" : "Running"} · ${elapsedText(elapsedMs)}`;
  if (cancelling || !limit) return line;
  return limit.keptAlive ? `${line} · kept alive` : `${line} · stops at ${Math.max(1, Math.round(limit.stopsAtMs / 1000))} s`;
}

export const LIVE_HINT = "dbt S2 must be live: run dbt S2: Go Live first.";

export type Tone = "info" | "warning" | "error";

export function outcomeTone(outcome: PreviewOutcome): Tone {
  switch (outcome) {
    case "rows":
    case "cancelled":
      return "info";
    case "notSent":
    case "notRun":
    case "tableMissing":
      return "warning";
    default:
      return "error";
  }
}

/** The first comment lines of the SQL document Open SQL shows. */
export function sqlPreamble(result: Pick<PreviewResult, "outcome" | "model" | "cte" | "target">): string {
  const scope = result.cte ? `${result.cte} in ${result.model}` : result.model;
  const sent = result.outcome === "notSent" || result.outcome === "tableMissing" ? "This is what would have been sent" : "This is what was sent";
  return `-- ${sent} to the warehouse for ${scope}, target ${result.target}.\n`;
}

// Cells

/** Shown in a cell; the detail pane shows the whole value. */
const CELL_CHARS = 200;

export interface CellView {
  text: string;
  look: "null" | "empty" | "value";
  align: "left" | "right";
  /** The cell shows less than the whole value. */
  shortened: boolean;
  /** The whole value's length in characters, when the page holds only its start. */
  length?: number;
}

export function alignOf(kind: CellKind): "left" | "right" {
  return kind === "number" ? "right" : "left";
}

/** One line: line breaks and tabs become visible marks. */
function oneLine(text: string): string {
  return text.replace(/\r\n|\r|\n/g, "⏎").replace(/\t/g, "⇥");
}

export function cellView(cell: ResultCell, kind: CellKind): CellView {
  const align = alignOf(kind);
  if (cell === null) return { text: "NULL", look: "null", align, shortened: false };
  if (typeof cell === "string") {
    if (cell === "") return { text: "empty", look: "empty", align, shortened: false };
    const line = oneLine(cell);
    const cut = line.length > CELL_CHARS;
    return { text: cut ? `${line.slice(0, CELL_CHARS)}…` : line, look: "value", align, shortened: cut || line !== cell };
  }
  return { text: `${oneLine(cell.text.slice(0, CELL_CHARS))}…`, look: "value", align, shortened: true, length: cell.length };
}

/** The value as the page holds it; a long value's start, marked as cut. */
export function cellPlain(cell: ResultCell): string | null {
  if (cell === null || typeof cell === "string") return cell;
  return `${cell.text}…`;
}

// Binary values

/** The bytes of `0x…` text; undefined for any other text. A half byte at the end, of a value that was cut, is left out. */
export function bytesOfHex(text: string): Uint8Array | undefined {
  if (!/^0x[0-9a-fA-F]*$/.test(text)) return undefined;
  const bytes = new Uint8Array((text.length - 2) >> 1);
  for (let i = 0; i < bytes.length; i++) bytes[i] = Number.parseInt(text.slice(2 + 2 * i, 4 + 2 * i), 16);
  return bytes;
}

/** How many bytes `0x…` text of this many characters stands for. */
export function byteCount(hexLength: number): number {
  return Math.max(0, (hexLength - 2) >> 1);
}

/** Control characters other than tab and line breaks, as their pictures (`␀`, `␛`, `␡`): visible, and safe to copy. */
function pictureControls(text: string): string {
  return text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/g, (found) =>
    found === "\u007f" ? "\u2421" : String.fromCharCode(0x2400 + found.charCodeAt(0)),
  );
}

/**
 * `0x…` read as UTF-8: a byte that is not UTF-8 is `\ufffd`. `whole` is false for the start of a longer value, whose last
 * character may be cut: its bytes are left out. Undefined for text that is not `0x…`.
 */
export function binaryAsText(hex: string, whole: boolean): string | undefined {
  const bytes = bytesOfHex(hex);
  if (bytes === undefined) return undefined;
  return pictureControls(new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes, { stream: !whole }));
}

/** A binary cell as `format` shows it; a cell that is not `0x…` stays as it is. */
export function showCell(cell: ResultCell, format: BinaryFormat): ResultCell {
  if (format === "hex" || cell === null) return cell;
  if (typeof cell === "string") return binaryAsText(cell, true) ?? cell;
  const text = binaryAsText(cell.text, false);
  return text === undefined ? cell : { text, length: cell.length };
}

/** The page as the panel shows it: each binary column in its format. The same page when every one is hex. */
export function showPage(page: ResultPage, formatOf: (column: ResultColumn, index: number) => BinaryFormat): ResultPage {
  const asText = page.columns.map((column, index) => column.kind === "binary" && formatOf(column, index) === "text");
  if (!asText.includes(true)) return page;
  return { columns: page.columns, rows: page.rows.map((row) => row.map((cell, index) => (asText[index] ? showCell(cell, "text") : cell))) };
}

/** Re-indents JSON text without reading its numbers into floats. Not JSON: unchanged. */
export function prettyJson(text: string): string {
  try {
    JSON.parse(text);
  } catch {
    return text;
  }
  let out = "";
  let depth = 0;
  let inString = false;
  const newline = () => `\n${"  ".repeat(depth)}`;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (inString) {
      out += ch;
      if (ch === "\\") out += text[++i];
      else if (ch === '"') inString = false;
      continue;
    }
    if (ch === " " || ch === "\n" || ch === "\r" || ch === "\t") continue;
    if (ch === '"') {
      inString = true;
      out += ch;
    } else if (ch === "{" || ch === "[") {
      const close = ch === "{" ? "}" : "]";
      let j = i + 1;
      while (/\s/.test(text[j] ?? "")) j++;
      if (text[j] === close) {
        out += ch + close;
        i = j;
      } else {
        depth++;
        out += ch + newline();
      }
    } else if (ch === "}" || ch === "]") {
      depth--;
      out += newline() + ch;
    } else if (ch === ",") out += `,${newline()}`;
    else if (ch === ":") out += ": ";
    else out += ch;
  }
  return out;
}

// Copy

/** A rectangle of cells, inclusive, 0-based; undefined copies the whole page. */
export interface CellRange {
  top: number;
  bottom: number;
  left: number;
  right: number;
}

function slice(page: ResultPage, range?: CellRange): { columns: ResultColumn[]; rows: ResultCell[][] } {
  if (!range) return page;
  const pick = <T>(items: T[]) => items.slice(range.left, range.right + 1);
  return { columns: pick(page.columns), rows: page.rows.slice(range.top, range.bottom + 1).map(pick) };
}

function tsvField(text: string): string {
  return text.replace(/\t/g, "\\t").replace(/\r/g, "\\r").replace(/\n/g, "\\n");
}

/** Header line, then one line per row; NULL is an empty field. */
export function toTsv(page: ResultPage, range?: CellRange): string {
  const { columns, rows } = slice(page, range);
  const lines = [columns.map((c) => tsvField(c.name)).join("\t")];
  for (const row of rows) lines.push(row.map((cell) => tsvField(cellPlain(cell) ?? "")).join("\t"));
  return `${lines.join("\n")}\n`;
}

function markdownField(text: string): string {
  return text.replace(/\\/g, "\\\\").replace(/\|/g, "\\|").replace(/\r\n|\r|\n/g, "<br>");
}

/** A Markdown table; NULL reads as *NULL*, numbers align right. */
export function toMarkdown(page: ResultPage, range?: CellRange): string {
  const { columns, rows } = slice(page, range);
  const line = (fields: string[]) => `| ${fields.join(" | ")} |`;
  const lines = [line(columns.map((c) => markdownField(c.name))), line(columns.map((c) => (alignOf(c.kind) === "right" ? "---:" : "---")))];
  for (const row of rows) lines.push(line(row.map((cell) => (cell === null ? "*NULL*" : markdownField(cellPlain(cell) ?? "")))));
  return `${lines.join("\n")}\n`;
}

function csvField(text: string): string {
  return /[",\r\n]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
}

/** RFC 4180: a header line, CRLF line ends; NULL is an empty field, an empty string `""`. */
export function toCsv(page: ResultPage): string {
  const lines = [page.columns.map((c) => csvField(c.name)).join(",")];
  for (const row of page.rows) lines.push(row.map((cell) => (cell === "" ? '""' : csvField(cellPlain(cell) ?? ""))).join(","));
  return `${lines.join("\r\n")}\r\n`;
}

// Layout

const CHAR_PX = 7.4;

/** Column widths in pixels, from the header and the first rows. */
export function columnWidths(page: ResultPage, sampleRows = 100): number[] {
  return page.columns.map((column, c) => {
    let chars = Math.max(column.name.length, column.type.length);
    for (const row of page.rows.slice(0, sampleRows)) {
      const view = cellView(row[c] ?? null, column.kind);
      chars = Math.max(chars, Math.min(view.text.length, 48));
    }
    return Math.round(Math.min(Math.max(chars * CHAR_PX + 20, 64), 380));
  });
}

/** As the goldens write times: `0.4 s` below ten seconds, `12 s` from ten, `1 min 05 s` from sixty. */
export function elapsedText(ms: number): string {
  const seconds = Math.max(0, ms) / 1000;
  if (seconds < 10) return `${(Math.floor(seconds * 10) / 10).toFixed(1)} s`;
  if (seconds < 60) return `${Math.floor(seconds)} s`;
  const whole = Math.floor(seconds);
  return `${Math.floor(whole / 60)} min ${String(whole % 60).padStart(2, "0")} s`;
}

export function rowsWord(n: number): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? "row" : "rows"}`;
}
