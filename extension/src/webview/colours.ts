import type { GraphNode } from "../generated/GraphNode";

const PALETTE = [
  "var(--vscode-charts-blue)",
  "var(--vscode-charts-green)",
  "var(--vscode-charts-purple)",
  "var(--vscode-charts-orange)",
  "var(--vscode-charts-yellow)",
  "var(--vscode-charts-red)",
];

const SAFE_COLOUR = /^(#[0-9a-f]{3,8}|[a-z]{3,30}|rgba?\([\d\s.,%]+\)|hsla?\([\d\s.,%deg]+\))$/i;

function hash(text: string): number {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619);
  return h >>> 0;
}

export interface LayerColours {
  /** Colour per layer, in the order layers first appear upstream to downstream. */
  layers: Map<string, string>;
  ofNode(node: GraphNode): string;
}

/** The project's `docs.node_color` where it sets one; otherwise a stable theme colour per layer. */
export function layerColours(nodes: GraphNode[]): LayerColours {
  const ordered = [...nodes].sort((a, b) => a.distance - b.distance);
  const declared = new Map<string, string>();
  for (const node of ordered) {
    if (node.color && SAFE_COLOUR.test(node.color.trim()) && !declared.has(node.layer)) declared.set(node.layer, node.color.trim());
  }
  const layers = new Map<string, string>();
  const used = new Set<number>();
  for (const node of ordered) {
    if (layers.has(node.layer)) continue;
    const own = declared.get(node.layer);
    if (own) {
      layers.set(node.layer, own);
      continue;
    }
    let slot = hash(node.layer) % PALETTE.length;
    for (let i = 0; i < PALETTE.length && used.has(slot); i++) slot = (slot + 1) % PALETTE.length;
    used.add(slot);
    layers.set(node.layer, PALETTE[slot]);
  }
  return {
    layers,
    ofNode: (node) => (node.color && SAFE_COLOUR.test(node.color.trim()) ? node.color.trim() : (layers.get(node.layer) ?? PALETTE[0])),
  };
}
