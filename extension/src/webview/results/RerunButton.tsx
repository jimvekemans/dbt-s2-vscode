import { RERUN_FILE_CHANGED } from "../../results";

/** Runs the same thing again; not after the file changed under a run of a selection, whose ranges no longer fit. */
export function RerunButton({ fileChanged, onRerun }: { fileChanged: boolean; onRerun(): void }) {
  return (
    <button className="button" disabled={fileChanged} onClick={onRerun} title={fileChanged ? RERUN_FILE_CHANGED : "Run this preview again"}>
      Rerun
    </button>
  );
}
