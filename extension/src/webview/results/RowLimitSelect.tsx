import { RERUN_FILE_CHANGED, ROW_LIMITS } from "../../results";

/** How many rows a run reads; a new limit runs it again, so it is disabled when Rerun is. */
export function RowLimitSelect({ rowLimit, fileChanged, onRowLimit }: { rowLimit: number; fileChanged: boolean; onRowLimit(rowLimit: number): void }) {
  return (
    <label className="limit" title={fileChanged ? RERUN_FILE_CHANGED : undefined}>
      <span>Rows</span>
      <select value={rowLimit} disabled={fileChanged} onChange={(e) => onRowLimit(Number(e.target.value))}>
        {ROW_LIMITS.map((n) => (
          <option key={n} value={n}>
            {n.toLocaleString("en-US")}
          </option>
        ))}
      </select>
    </label>
  );
}
