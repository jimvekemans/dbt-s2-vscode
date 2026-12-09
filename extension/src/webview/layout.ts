// Turns a GraphPayload into positioned nodes and routed edges, with ELK (layered, ports per column).

import ELK from "elkjs/lib/elk.bundled.js";
import type { ElkExtendedEdge, ElkNode, ElkPort } from "elkjs/lib/elk-api";
import type { GraphColumn } from "../generated/GraphColumn";
import type { GraphEdge } from "../generated/GraphEdge";
import type { GraphNode } from "../generated/GraphNode";
import type { GraphPayload } from "../generated/GraphPayload";
import { isRowUse, labelWords } from "../words";

export const HEADER = 52;
export const ROW = 26;
/** Height of one line of a column note, and the most lines a note gets. */
export const NOTE_LINE = 15;
const NOTE_MAX_LINES = 3;
const NOTE_WIDTH = 300;
export const TOGGLE = 30;
export const PROBLEM = 56;
const MIN_WIDTH = 216;
const MAX_WIDTH = 320;
/** The key of a primary key column and the gap after it. */
const KEY = 20;

export interface Point {
  x: number;
  y: number;
}

export interface LaidNode {
  node: GraphNode;
  x: number;
  y: number;
  width: number;
  height: number;
  /** Columns drawn in the node. */
  shown: GraphColumn[];
  /** Whether the node has a column list the user can open or close. */
  collapsible: boolean;
  expanded: boolean;
  /** Lines of the untraced or uncertain note drawn under a column, by column. */
  noteLines: Map<string, number>;
}

export interface LaidEdge {
  id: string;
  edge: GraphEdge;
  source: string;
  target: string;
  sourceHandle: string;
  targetHandle: string;
  points: Point[];
  label: { text: string; x: number; y: number; width: number; height: number } | null;
  rowUse: boolean;
}

export interface Layout {
  nodes: LaidNode[];
  edges: LaidEdge[];
  width: number;
  height: number;
}

/** Handle ids: `in:` / `out:` plus the column, or nothing for the node itself. */
export const handleId = (side: "in" | "out", column: string | null) => `${side}:${column ?? ""}`;

/** Text width in pixels for each kind of text the graph draws. */
export type Measure = (text: string, kind: "title" | "meta" | "column" | "picked" | "type" | "label") => number;

const PER_CHAR = { title: 7.8, meta: 6.4, column: 7.3, picked: 7.8, type: 6.7, label: 6.4 };
export const estimate: Measure = (text, kind) => text.length * PER_CHAR[kind];

function nodeWidth(node: GraphNode, shown: GraphColumn[], picked: string | null, measure: Measure): number {
  const title = measure(node.display, "title") + 64;
  const meta = measure(`${node.layer} · ${node.materialization}`, "meta") + 40;
  const key = shown.some((c) => c.primaryKey) ? KEY : 0;
  const cols = Math.max(
    0,
    ...shown.map((c) => measure(c.name, c.name === picked ? "picked" : "column") + (c.dataType ? measure(c.dataType, "type") + 8 : 0) + key + 60),
  );
  return Math.ceil(Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, title, meta, cols)));
}

export const noteHeight = (lines: number) => (lines > 0 ? lines * NOTE_LINE + 4 : 0);

export function rowTop(laid: Pick<LaidNode, "shown" | "noteLines" | "node">, index: number): number {
  let y = HEADER + (laid.node.problem ? PROBLEM : 0);
  for (let i = 0; i < index; i++) y += ROW + noteHeight(laid.noteLines.get(laid.shown[i].name) ?? 0);
  return y;
}

/** Sizes every node; the centre and each node in `expanded` list their columns. */
export function sizeNodes(graph: GraphPayload, expanded: ReadonlySet<string>, measure: Measure = estimate): LaidNode[] {
  const columnMode = graph.column !== null;
  return graph.nodes.map((node) => {
    const collapsible = !columnMode && node.columns.length > 0;
    const open = columnMode || expanded.has(node.id);
    const shown = open ? node.columns : [];
    const noted = columnMode ? shown.filter((c) => c.note) : [];
    let width = nodeWidth(node, shown, node.id === graph.centre ? graph.column : null, measure);
    if (noted.length > 0) width = Math.max(width, NOTE_WIDTH);
    const noteLines = new Map<string, number>();
    for (const c of noted) {
      const lines = Math.ceil((measure(c.note!, "meta") * 1.05) / (width - 46));
      noteLines.set(c.name, Math.min(NOTE_MAX_LINES, Math.max(1, lines)));
    }
    const laid: LaidNode = { node, x: 0, y: 0, width, height: 0, shown, collapsible, expanded: open, noteLines };
    laid.height = rowTop(laid, shown.length) + (collapsible ? TOGGLE : shown.length > 0 ? 6 : 0);
    return laid;
  });
}

function edgeLabel(edge: GraphEdge): string {
  if (edge.kind === "model" || edge.label.trim() === "") return "";
  return labelWords(edge.label);
}

const elk = new ELK();

/** With `transforms` false, edges carry no label (copied, renamed, ...): only the lineage is drawn. */
export async function layoutGraph(
  graph: GraphPayload,
  expanded: ReadonlySet<string>,
  measure: Measure = estimate,
  transforms = true,
): Promise<Layout> {
  const columnMode = graph.column !== null;
  // On a column's path, a model that only reads the centre's rows through other columns is not on the path.
  const onPath = new Set([graph.centre]);
  if (columnMode)
    for (const edge of graph.edges)
      if (edge.kind !== "model") {
        onPath.add(edge.from.node);
        onPath.add(edge.to.node);
      }
  const shownGraph = columnMode ? { ...graph, nodes: graph.nodes.filter((n) => onPath.has(n.id)) } : graph;
  const laid = sizeNodes(shownGraph, expanded, measure);
  const byId = new Map(laid.map((l) => [l.node.id, l]));
  const minDistance = Math.min(0, ...shownGraph.nodes.map((n) => n.distance));

  const ports = (l: LaidNode): ElkPort[] => {
    const list: ElkPort[] = [
      { id: `${l.node.id}|${handleId("in", null)}`, x: 0, y: HEADER / 2, width: 1, height: 1, layoutOptions: { "elk.port.side": "WEST" } },
      { id: `${l.node.id}|${handleId("out", null)}`, x: l.width - 1, y: HEADER / 2, width: 1, height: 1, layoutOptions: { "elk.port.side": "EAST" } },
    ];
    l.shown.forEach((c, i) => {
      const y = rowTop(l, i) + ROW / 2;
      list.push(
        { id: `${l.node.id}|${handleId("in", c.name)}`, x: 0, y, width: 1, height: 1, layoutOptions: { "elk.port.side": "WEST" } },
        { id: `${l.node.id}|${handleId("out", c.name)}`, x: l.width - 1, y, width: 1, height: 1, layoutOptions: { "elk.port.side": "EAST" } },
      );
    });
    return list;
  };

  const resolve = (node: string, column: string | null, side: "in" | "out"): string | null => {
    const l = byId.get(node);
    if (!l) return null;
    const has = column !== null && l.shown.some((c) => c.name === column);
    return handleId(side, has ? column : null);
  };

  const edges: LaidEdge[] = [];
  const elkEdges: ElkExtendedEdge[] = [];
  const seen = new Set<string>();
  // The model view draws model edges; a column's path draws its value and row edges only.
  const wanted = (edge: GraphEdge) => (columnMode ? edge.kind !== "model" : edge.kind === "model");
  graph.edges.forEach((edge) => {
    if (!wanted(edge)) return;
    const sourceHandle = resolve(edge.from.node, edge.from.column, "out");
    const targetHandle = resolve(edge.to.node, edge.to.column, "in");
    if (!sourceHandle || !targetHandle || edge.from.node === edge.to.node) return;
    const text = transforms ? edgeLabel(edge) : "";
    const rowUse = edge.kind === "rows" || isRowUse(edge.label);
    const key = `${edge.from.node}|${sourceHandle}>${edge.to.node}|${targetHandle}|${text}|${rowUse}`;
    if (seen.has(key)) return;
    seen.add(key);
    const id = `e${edges.length}`;
    edges.push({
      id,
      edge,
      source: edge.from.node,
      target: edge.to.node,
      sourceHandle,
      targetHandle,
      points: [],
      label: null,
      rowUse,
    });
    elkEdges.push({
      id,
      sources: [`${edge.from.node}|${sourceHandle}`],
      targets: [`${edge.to.node}|${targetHandle}`],
      labels: text ? [{ id: `${id}-label`, text, width: Math.ceil(measure(text, "label")) + 16, height: 18 }] : [],
    });
  });

  const root: ElkNode = {
    id: "root",
    layoutOptions: {
      "elk.algorithm": "layered",
      "elk.direction": "RIGHT",
      "elk.edgeRouting": "ORTHOGONAL",
      "elk.partitioning.activate": "true",
      "elk.layered.spacing.nodeNodeBetweenLayers": "88",
      "elk.layered.spacing.edgeNodeBetweenLayers": "20",
      "elk.layered.spacing.edgeEdgeBetweenLayers": "10",
      "elk.spacing.nodeNode": "28",
      "elk.spacing.edgeEdge": "10",
      "elk.spacing.edgeLabel": "4",
      "elk.layered.nodePlacement.strategy": "NETWORK_SIMPLEX",
      "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
      "elk.edgeLabels.placement": "CENTER",
      "elk.layered.edgeLabels.sideSelection": "SMART_UP",
      "elk.padding": "[top=24,left=24,bottom=24,right=24]",
    },
    children: laid.map((l) => ({
      id: l.node.id,
      width: l.width,
      height: l.height,
      ports: ports(l),
      layoutOptions: {
        "elk.portConstraints": "FIXED_POS",
        "elk.partitioning.partition": String(l.node.distance - minDistance),
      },
    })),
    edges: elkEdges,
  };

  const result = await elk.layout(root);
  for (const child of result.children ?? []) {
    const l = byId.get(child.id);
    if (l) {
      l.x = child.x ?? 0;
      l.y = child.y ?? 0;
    }
  }
  const laidEdges = new Map(edges.map((e) => [e.id, e]));
  for (const e of (result.edges ?? []) as ElkExtendedEdge[]) {
    const target = laidEdges.get(e.id);
    if (!target) continue;
    const section = e.sections?.[0];
    if (section) target.points = [section.startPoint, ...(section.bendPoints ?? []), section.endPoint];
    const label = e.labels?.[0];
    if (label && label.text) {
      target.label = { text: label.text, x: label.x ?? 0, y: label.y ?? 0, width: label.width ?? 0, height: label.height ?? 0 };
    }
  }
  return { nodes: laid, edges, width: result.width ?? 0, height: result.height ?? 0 };
}
