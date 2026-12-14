// The descriptions the user has typed and not saved, per model. Kept outside React, so that a keystroke draws the
// one field it is typed in, and the counters, and no other row: a field subscribes to its own text.

import { cleanDescription, type Draft, type SaveRequest, type SavedDrafts } from "../../docsText";

/** The key of the model's own description; a column's is `columnKey(name)`. */
export const MODEL_KEY = "model";
export const columnKey = (name: string): string => `col:${name}`;

interface NodeDraft {
  description: string | undefined;
  columns: Map<string, string>;
}

const PERSIST_MS = 300;

export class Drafts {
  private readonly nodes = new Map<string, NodeDraft>();
  private readonly keyed = new Map<string, Set<() => void>>();
  private readonly whole = new Set<() => void>();
  private readonly typing = new Set<() => void>();
  private counter = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    saved: SavedDrafts | undefined,
    private readonly persist: (saved: SavedDrafts) => void,
  ) {
    for (const entry of saved?.drafts ?? []) this.nodes.set(entry.node, { description: entry.description, columns: new Map(entry.columns) });
  }

  /** The text typed in a field, or undefined when it holds what the model has. */
  getText = (node: string, key: string): string | undefined => {
    const draft = this.nodes.get(node);
    return key === MODEL_KEY ? draft?.description : draft?.columns.get(key.slice("col:".length));
  };

  /** What the model's draft holds, for what a save sends. */
  draftOf = (node: string): Draft => {
    const draft = this.nodes.get(node);
    return { description: draft?.description, columns: draft?.columns ?? new Map() };
  };

  /** Changes with every edit, discard and drop: what the counters and the save button read. */
  revision = (): number => this.counter;

  /** `text` was typed in a field whose saved text is `base`. Typing the saved text again leaves no draft. */
  edit(node: string, key: string, text: string, base: string): void {
    const draft = this.nodes.get(node) ?? { description: undefined, columns: new Map<string, string>() };
    if (key === MODEL_KEY) draft.description = text === base ? undefined : text;
    else if (text === base) draft.columns.delete(key.slice("col:".length));
    else draft.columns.set(key.slice("col:".length), text);
    this.keep(node, draft);
    this.changed(node, [key]);
    for (const listener of [...this.typing]) listener();
  }

  /** The user's *Discard*: every draft of the model goes. */
  discard(node: string): void {
    const draft = this.nodes.get(node);
    if (!draft) return;
    const keys = [...(draft.description === undefined ? [] : [MODEL_KEY]), ...[...draft.columns.keys()].map(columnKey)];
    this.nodes.delete(node);
    this.changed(node, keys);
  }

  /** What a save wrote is no draft any more; what was typed since is. */
  dropSent(request: SaveRequest): void {
    const draft = this.nodes.get(request.node);
    if (!draft) return;
    const keys: string[] = [];
    if (request.description !== undefined && draft.description !== undefined && cleanDescription(draft.description) === request.description) {
      draft.description = undefined;
      keys.push(MODEL_KEY);
    }
    for (const { name, description } of request.columns) {
      const text = draft.columns.get(name);
      if (text !== undefined && cleanDescription(text) === description) {
        draft.columns.delete(name);
        keys.push(columnKey(name));
      }
    }
    this.keep(request.node, draft);
    this.changed(request.node, keys);
  }

  private keep(node: string, draft: NodeDraft): void {
    if (draft.description === undefined && draft.columns.size === 0) this.nodes.delete(node);
    else this.nodes.set(node, draft);
  }

  private changed(node: string, keys: string[]): void {
    this.counter++;
    for (const key of keys) for (const listener of [...(this.keyed.get(`${node}\u0000${key}`) ?? [])]) listener();
    for (const listener of [...this.whole]) listener();
    this.schedulePersist();
  }

  /** A field listens to its own text. */
  subscribe(node: string, key: string, listener: () => void): () => void {
    const id = `${node}\u0000${key}`;
    const set = this.keyed.get(id) ?? new Set();
    set.add(listener);
    this.keyed.set(id, set);
    return () => {
      set.delete(listener);
      if (set.size === 0 && this.keyed.get(id) === set) this.keyed.delete(id);
    };
  }

  /** The counters and the save button listen to every change. */
  subscribeAll = (listener: () => void): (() => void) => {
    this.whole.add(listener);
    return () => {
      this.whole.delete(listener);
    };
  };

  /** Listens to what the user types, and to nothing else. */
  subscribeEdits(listener: () => void): () => void {
    this.typing.add(listener);
    return () => {
      this.typing.delete(listener);
    };
  }

  toSaved(): SavedDrafts {
    return {
      drafts: [...this.nodes].map(([node, draft]) => ({
        node,
        ...(draft.description === undefined ? {} : { description: draft.description }),
        columns: [...draft.columns],
      })),
    };
  }

  private schedulePersist(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.persist(this.toSaved()), PERSIST_MS);
  }
}
