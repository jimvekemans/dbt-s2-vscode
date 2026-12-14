// The Lineage, Results, Modified, Documentation and Sources views of the panel, each offered by a context key of its own.

export type PanelView = "lineage" | "results" | "modified" | "docs" | "sources";

/** The context key each view's `when` waits for (package.json). */
export const PANEL_VIEW_KEYS: Record<PanelView, string> = {
  lineage: "dbtS2.lineageView",
  results: "dbtS2.resultsView",
  modified: "dbtS2.modifiedView",
  docs: "dbtS2.docsView",
  sources: "dbtS2.sourcesView",
};

const VIEWS = Object.keys(PANEL_VIEW_KEYS) as PanelView[];

type SetContext = (key: string, value: boolean) => PromiseLike<unknown>;

/**
 * Offers the panel views while a project is open.
 *
 * VS Code saves which tabs the panel has only once the panel has been on screen. A view offered
 * before that can lose its tab again when VS Code rebuilds the tabs from what it saved, and the
 * tab comes back only when the view is offered anew. So the first view to open offers the others
 * again: the panel is on screen by then, and the tabs are saved.
 */
export class PanelTabs {
  private offered = false;
  private readonly open = new Set<PanelView>();
  private last: Promise<unknown> = Promise.resolve();

  constructor(private readonly setContext: SetContext) {}

  /** Offers every view, or none. */
  offer(offered: boolean): Promise<unknown> {
    return this.after(async () => {
      if (offered === this.offered) return;
      this.offered = offered;
      for (const key of Object.values(PANEL_VIEW_KEYS)) await this.setContext(key, offered);
    });
  }

  /** A view got its webview. The others are offered again, unless one is open: that would close it. */
  viewOpened(view: PanelView): Promise<unknown> {
    this.open.add(view);
    return this.after(async () => {
      if (!this.offered) return;
      for (const other of VIEWS.filter((candidate) => candidate !== view && !this.open.has(candidate))) {
        await this.setContext(PANEL_VIEW_KEYS[other], false);
        await this.setContext(PANEL_VIEW_KEYS[other], true);
      }
    });
  }

  viewClosed(view: PanelView): void {
    this.open.delete(view);
  }

  /** Once VS Code has been told everything asked so far: a view can be opened by command then. */
  settled(): Promise<unknown> {
    return this.last;
  }

  /** One change at a time, in the order asked; a failed one does not stop the next. */
  private after(step: () => Promise<void>): Promise<unknown> {
    this.last = this.last.then(step).catch(() => undefined);
    return this.last;
  }
}
