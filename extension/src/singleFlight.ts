// One run of a task at a time, and one more behind it: a burst of requests costs two runs, not one each. No `vscode`: unit-tested.

/** `run()` starts the task, or, when it is running, asks for one more run after it; every call in the meantime shares that one. */
export class SingleFlight {
  private running: Promise<void> | undefined;
  private trailing: Promise<void> | undefined;

  constructor(private readonly task: () => Promise<void>) {}

  run(): Promise<void> {
    if (!this.running) return this.start();
    this.trailing ??= this.running
      .then(
        () => undefined,
        () => undefined,
      )
      .then(() => {
        this.trailing = undefined;
        return this.start();
      });
    return this.trailing;
  }

  private start(): Promise<void> {
    const started: Promise<void> = this.task().finally(() => {
      // With a run waiting behind this one, the slot is handed over, never left free for a third to take.
      if (this.running === started && !this.trailing) this.running = undefined;
    });
    this.running = started;
    return started;
  }
}
