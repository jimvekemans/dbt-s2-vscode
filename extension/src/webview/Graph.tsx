import { Background, BackgroundVariant, Controls, MarkerType, ReactFlow, useReactFlow, type EdgeTypes, type NodeTypes } from "@xyflow/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { GraphPayload } from "../generated/GraphPayload";
import type { TextRange } from "../generated/TextRange";
import type { LayerColours } from "./colours";
import { estimate, layoutGraph, type Layout, type Measure } from "./layout";
import { NodeCard, type CardNode } from "./NodeCard";
import { RoutedEdge, type RoutedEdgeType } from "./RoutedEdge";
import { prefersReducedMotion } from "./vscode";

/** Measures with the fonts the theme gives the page, so names are not cut off. */
function canvasMeasure(): Measure {
  const context = document.createElement("canvas").getContext("2d");
  if (!context) return estimate;
  const style = getComputedStyle(document.body);
  const ui = style.getPropertyValue("--vscode-font-family").trim() || "sans-serif";
  const mono = style.getPropertyValue("--vscode-editor-font-family").trim() || "monospace";
  const fonts = {
    title: `600 13px ${ui}`,
    meta: `11px ${ui}`,
    column: `12px ${mono}`,
    picked: `600 12px ${mono}`,
    type: `11px ${mono}`,
    label: `11px ${ui}`,
  };
  const cache = new Map<string, number>();
  return (text, kind) => {
    const key = `${kind}|${text}`;
    let width = cache.get(key);
    if (width === undefined) {
      context.font = fonts[kind];
      width = context.measureText(text).width;
      cache.set(key, width);
    }
    return width;
  };
}

/** Room for the zoom controls, top right. */
const FIT_PADDING = { top: "16px", right: "52px", bottom: "16px", left: "16px" } as const;

const nodeTypes: NodeTypes = { card: NodeCard };
const edgeTypes: EdgeTypes = { routed: RoutedEdge };

interface Props {
  graph: GraphPayload;
  colours: LayerColours;
  onOpen(uri: string, range?: TextRange): void;
  onRecentre(node: string): void;
  onPick(node: string, column: string): void;
  onLaidOut(): void;
  /** Whether edges say how each column is transformed. */
  transforms: boolean;
}

export function Graph({ graph, colours, onOpen, onRecentre, onPick, onLaidOut, transforms }: Props) {
  const flow = useReactFlow();
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [layout, setLayout] = useState<Layout | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [hovered, setHovered] = useState<string | null>(null);
  const fittedFor = useRef<string>("");
  const measure = useMemo(canvasMeasure, []);
  const toggled = useRef<string | null>(null);

  useEffect(() => {
    setExpanded(new Set());
    setSelected(null);
  }, [graph.centre, graph.column]);

  useEffect(() => {
    let live = true;
    layoutGraph(graph, expanded, measure, transforms).then(
      (result) => live && setLayout(result),
      (error) => console.error("layout failed", error),
    );
    return () => {
      live = false;
    };
  }, [graph, expanded, measure, transforms]);

  // Fit once per graph, not on every expand.
  useEffect(() => {
    if (!layout) return;
    const key = `${graph.centre}|${graph.column}|${graph.nodes.length}|${graph.edges.length}`;
    if (fittedFor.current === key) return;
    fittedFor.current = key;
    requestAnimationFrame(() => {
      void flow.fitView({ padding: FIT_PADDING, maxZoom: 1, minZoom: 0.5, duration: prefersReducedMotion() ? 0 : 200 });
      onLaidOut();
    });
  }, [layout, graph, flow, onLaidOut]);

  // After opening a column list, bring the whole card into view, zooming out only if it must.
  useEffect(() => {
    const id = toggled.current;
    const laid = layout?.nodes.find((n) => n.node.id === id);
    toggled.current = null;
    const box = document.querySelector(".react-flow")?.getBoundingClientRect();
    if (!laid || !box) return;
    const { x, y, zoom } = flow.getViewport();
    const fit = Math.max(0.5, Math.min(zoom, (box.height - 32) / laid.height, (box.width - 68) / laid.width));
    const top = laid.y * zoom + y;
    const left = laid.x * zoom + x;
    const inside = fit === zoom && top >= 0 && left >= 0 && top + laid.height * zoom <= box.height && left + laid.width * zoom <= box.width;
    if (!inside)
      void flow.setCenter(laid.x + laid.width / 2, laid.y + laid.height / 2, { zoom: fit, duration: prefersReducedMotion() ? 0 : 200 });
  }, [layout, flow]);

  const byId = useMemo(() => new Map(layout?.nodes.map((n) => [n.node.id, n]) ?? []), [layout]);

  const focusNode = useCallback(
    (id: string) => {
      const button = document.querySelector<HTMLButtonElement>(`button.card-title-button[data-node="${CSS.escape(id)}"]`);
      button?.focus({ preventScroll: true });
      const laid = byId.get(id);
      if (!laid) return;
      const { x, y, zoom } = flow.getViewport();
      const box = document.querySelector(".react-flow")?.getBoundingClientRect();
      if (!box) return;
      const left = laid.x * zoom + x;
      const top = laid.y * zoom + y;
      const outside = left < 0 || top < 0 || left + laid.width * zoom > box.width || top + laid.height * zoom > box.height;
      if (outside)
        void flow.setCenter(laid.x + laid.width / 2, laid.y + laid.height / 2, { zoom, duration: prefersReducedMotion() ? 0 : 150 });
    },
    [byId, flow],
  );

  const onArrow = useCallback(
    (id: string, key: string) => {
      const from = byId.get(id);
      if (!from || !layout) return;
      const cx = from.x + from.width / 2;
      const cy = from.y + from.height / 2;
      let best: { id: string; score: number } | null = null;
      for (const other of layout.nodes) {
        if (other.node.id === id) continue;
        const dx = other.x + other.width / 2 - cx;
        const dy = other.y + other.height / 2 - cy;
        const along = key === "ArrowRight" ? dx : key === "ArrowLeft" ? -dx : key === "ArrowDown" ? dy : -dy;
        const across = key === "ArrowRight" || key === "ArrowLeft" ? Math.abs(dy) : Math.abs(dx);
        if (along <= 1) continue;
        const score = along + across * 2;
        if (!best || score < best.score) best = { id: other.node.id, score };
      }
      if (best) focusNode(best.id);
    },
    [byId, layout, focusNode],
  );

  const active = hovered ?? selected;
  const connected = useMemo(() => {
    const set = new Set<string>();
    if (!active || !layout) return set;
    for (const e of layout.edges) if (e.source === active || e.target === active) set.add(e.id);
    return set;
  }, [active, layout]);

  const nodes: CardNode[] = useMemo(() => {
    if (!layout) return [];
    const neighbours = new Set<string>();
    if (active)
      for (const e of layout.edges)
        if (e.source === active || e.target === active) {
          neighbours.add(e.source);
          neighbours.add(e.target);
        }
    // Upstream first, then top to bottom: the Tab order follows the picture.
    const ordered = [...layout.nodes].sort((a, b) => a.x - b.x || a.y - b.y);
    return ordered.map((laid) => ({
      id: laid.node.id,
      type: "card" as const,
      position: { x: laid.x, y: laid.y },
      width: laid.width,
      height: laid.height,
      draggable: false,
      selectable: false,
      focusable: false,
      data: {
        laid,
        colour: colours.ofNode(laid.node),
        centre: laid.node.id === graph.centre,
        pickedColumn: graph.column,
        selected: selected === laid.node.id,
        dim: active !== null && laid.node.id !== active && !neighbours.has(laid.node.id),
        onSelect: (id) => setSelected((s) => (s === id ? null : id)),
        onOpen: (id) => {
          const uri = byId.get(id)?.node.uri;
          if (uri) onOpen(uri);
        },
        onRecentre,
        onPick,
        onToggle: (id) => {
          if (!byId.get(id)?.expanded) toggled.current = id;
          setExpanded((s) => {
            const next = new Set(s);
            if (next.has(id)) next.delete(id);
            else next.add(id);
            return next;
          });
        },
        onArrow,
        onFocusChange: setHovered,
      },
    }));
  }, [layout, colours, graph, selected, active, byId, onOpen, onRecentre, onPick, onArrow]);


  const edges: RoutedEdgeType[] = useMemo(() => {
    if (!layout) return [];
    return layout.edges.map((laid) => {
      const on = connected.has(laid.id);
      return {
        id: laid.id,
        type: "routed" as const,
        source: laid.source,
        target: laid.target,
        sourceHandle: laid.sourceHandle,
        targetHandle: laid.targetHandle,
        focusable: false,
        selectable: false,
        markerEnd: {
          type: MarkerType.ArrowClosed,
          width: 14,
          height: 14,
          color: on ? "var(--edge-on)" : laid.rowUse ? "var(--edge-rows)" : "var(--edge)",
        },
        data: { laid, highlight: on, dim: active !== null && !on, onOpenAt: onOpen },
      };
    });
  }, [layout, connected, active, onOpen]);

  return (
    <ReactFlow
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      edgeTypes={edgeTypes}
      nodesDraggable={false}
      nodesConnectable={false}
      nodesFocusable={false}
      edgesFocusable={false}
      elementsSelectable={false}
      panOnScroll
      zoomOnScroll={false}
      zoomOnPinch
      zoomOnDoubleClick={false}
      minZoom={0.2}
      maxZoom={2}
      onlyRenderVisibleElements={false}
      onPaneClick={() => setSelected(null)}
      onNodeMouseEnter={(_, node) => setHovered(node.id)}
      onNodeMouseLeave={() => setHovered(null)}
      aria-label="Lineage graph"
    >
      <Background variant={BackgroundVariant.Dots} gap={22} size={1} />
      <Controls showInteractive={false} position="top-right" fitViewOptions={{ padding: FIT_PADDING, maxZoom: 1 }} />
    </ReactFlow>
  );
}
