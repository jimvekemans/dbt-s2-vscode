// What a restart that dbt S2 makes of a project's server owes the project afterwards. No `vscode` import: unit-tested.

/**
 * Per project, the target it was live on when dbt S2 restarted its server: the "was live" note. Only the resume of that
 * very restart reads it, and reading removes it.
 */
export class LiveBeforeRestart {
  private readonly notes = new Map<string, { restart: number; liveOn: string | null }>();
  private restarts = 0;

  /** A restart begins; `liveOn` is undefined when the project is not live. The number its resume takes the note with. */
  restartBegins(project: string, liveOn: string | null | undefined): number | undefined {
    if (liveOn === undefined) return undefined;
    const restart = ++this.restarts;
    this.notes.set(project, { restart, liveOn });
    return restart;
  }

  /** The target to be live on again, read and removed together; undefined when nothing is owed to this restart. */
  take(project: string, restart: number): { liveOn: string | null } | undefined {
    const note = this.notes.get(project);
    if (note?.restart !== restart) return undefined;
    this.notes.delete(project);
    return { liveOn: note.liveOn };
  }

  /** The user went live, went offline or restarted the server: no restart resumes the project after that. */
  userActed(project: string): void {
    this.notes.delete(project);
  }
}
