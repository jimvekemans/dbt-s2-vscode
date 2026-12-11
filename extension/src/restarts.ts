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

/** The runs and statements of the Results panel in progress, per project: a restart for routing waits until none is. */
export class RunsInProgress {
  private readonly counts = new Map<string, number>();
  private readonly waiting = new Map<string, () => void>();

  /** `send` counts as in progress for the project until it settles. */
  async around<R>(project: string, send: () => Promise<R>): Promise<R> {
    this.counts.set(project, (this.counts.get(project) ?? 0) + 1);
    try {
      return await send();
    } finally {
      const left = (this.counts.get(project) ?? 1) - 1;
      if (left > 0) this.counts.set(project, left);
      else this.release(project);
    }
  }

  /** `then` now when nothing of the project is in progress, else once the last of it has ended; a later one replaces it. */
  afterRuns(project: string, then: () => void): void {
    if (this.counts.has(project)) this.waiting.set(project, then);
    else then();
  }

  private release(project: string): void {
    const then = this.waiting.get(project);
    this.counts.delete(project);
    this.waiting.delete(project);
    then?.();
  }
}
