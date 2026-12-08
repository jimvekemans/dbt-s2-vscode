import { Controls, MarkerType, ReactFlow, ReactFlowProvider, useReactFlow, type EdgeTypes, type NodeTypes } from "@xyflow/react";
import { useCallback, useEffect, useMemo, useState, type KeyboardEvent } from "react";
import type { PlanView } from "../../planBridge";
import { describeMoves, PLAN_TEXT, type Category } from "../../planCards";
import { buildModel, stepNextTo, type Way } from "../../planModel";
import { Details } from "./Details";
import { onHostMessage, prefersReducedMotion, vscode } from "./host";
import { WarningIcon } from "./icons";
import { PlanCard, type PlanCardNode } from "./PlanCard";
import { PlanLink, type PlanLinkEdge } from "./PlanLink";

const nodeTypes: NodeTypes = { step: PlanCard };
const edgeTypes: EdgeTypes = { link: PlanLink };

/** Room for the zoom controls, top right. */
const FIT = { padding: { top: "16px", right: "52px", bottom: "16px", left: "16px" }, maxZoom: 1, minZoom: 0.15 } as const;

const ARROWS: Record<string, Way> = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right" };
const LEGEND: Category[] = ["read", "join", "group", "shape", "move"];

type Shown = Extract<PlanView, { kind: "plan" }>;

export function PlanApp() {
  const [view, setView] = useState<PlanView | null>(null);
  const [drawn, setDrawn] = useState(0);
  const [asked, setAsked] = useState<{ key: string; times: number } | null>(null);
  useEffect(() => {
    const stop = onHostMessage((message) => {
      if (message.type === "view") {
        setView(message.view);
        if (message.view.kind === "plan") setDrawn((times) => times + 1);
      }
      else setAsked((before) => ({ key: message.key, times: (before?.times ?? 0) + 1 }));
    });
    vscode.postMessage({ type: "ready" });
    return stop;
  }, []);
  if (view?.kind === "plan")
    return (
      <ReactFlowProvider key={drawn}>
        <Diagram view={view} asked={asked} />
      </ReactFlowProvider>
    );
  const text = view?.text ?? PLAN_TEXT.none;
  return (
    <main className="plan-notice" aria-live="polite">
      {view?.working && <span className="spinner" aria-hidden="true" />}
      <p>{text}</p>
    </main>
  );
}

function Diagram({ view, asked }: { view: Shown; asked: { key: string; times: number } | null }) {
  const flow = useReactFlow();
  const model = useMemo(() => buildModel(view.steps), [view.steps]);
  const [selected, setSelected] = useState<string | null>(null);
  const [tabStop, setTabStop] = useState("0");

  useEffect(() => {
    setSelected(null);
    setTabStop("0");
  }, [model]);

  // A plan is a long chain more often than a wide tree: start at a size that reads, at the answer, and let Fit show it whole.
  useEffect(() => {
    requestAnimationFrame(() => {
      const frame = document.querySelector(".react-flow")?.getBoundingClientRect();
      const root = model.layout.boxes[0];
      if (!frame || !root) return;
      const { width, height } = model.layout;
      const whole = Math.min((frame.width - 68) / width, (frame.height - 32) / height);
      const zoom = Math.min(1, Math.max(0.75, whole));
      const centre = width * zoom <= frame.width - 68 ? width / 2 : root.x + root.width / 2;
      void flow.setViewport({ zoom, x: frame.width / 2 - centre * zoom, y: 16 - root.y * zoom });
    });
  }, [model, flow]);

  const reveal = useCallback(
    (key: string) => {
      const box = model.layout.boxes.find((placed) => placed.key === key);
      const frame = document.querySelector(".react-flow")?.getBoundingClientRect();
      if (!box || !frame) return;
      const { x, y, zoom } = flow.getViewport();
      const left = box.x * zoom + x;
      const top = box.y * zoom + y;
      const outside = left < 0 || top < 0 || left + box.width * zoom > frame.width || top + box.height * zoom > frame.height;
      if (outside) void flow.setCenter(box.x + box.width / 2, box.y + box.height / 2, { zoom, duration: prefersReducedMotion() ? 0 : 150 });
    },
    [model, flow],
  );

  const goTo = useCallback(
    (key: string) => {
      setTabStop(key);
      document.querySelector<HTMLButtonElement>(`button[data-step="${key}"]`)?.focus({ preventScroll: true });
      reveal(key);
    },
    [reveal],
  );

  // The outline in the side bar picked a step.
  useEffect(() => {
    if (!asked || !model.cards.has(asked.key)) return;
    setSelected(asked.key);
    setTabStop(asked.key);
    requestAnimationFrame(() => requestAnimationFrame(() => reveal(asked.key)));
  }, [asked, model, reveal]);

  // Opening the details narrows the diagram: keep the step in sight.
  useEffect(() => {
    if (selected) requestAnimationFrame(() => requestAnimationFrame(() => reveal(selected)));
  }, [selected, reveal]);

  const pick = useCallback((key: string) => {
    setTabStop(key);
    setSelected((now) => (now === key ? null : key));
  }, []);

  const onArrow = useCallback(
    (key: string, event: KeyboardEvent<HTMLButtonElement>) => {
      const way = ARROWS[event.key];
      if (way) {
        event.preventDefault();
        const next = stepNextTo(model, key, way);
        if (!next) return;
        goTo(next);
        if (selected !== null) setSelected(next);
      } else if (event.key === "Escape") setSelected(null);
      else if (event.key === "Home") goTo("0");
    },
    [model, goTo, selected],
  );

  const onZoomKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "+" || event.key === "=") void flow.zoomIn();
    else if (event.key === "-") void flow.zoomOut();
    else if (event.key === "0") void flow.fitView({ ...FIT, duration: prefersReducedMotion() ? 0 : 150 });
  };

  const nodes: PlanCardNode[] = useMemo(
    () =>
      model.layout.boxes.map((box) => ({
        id: `s${box.key}`,
        type: "step" as const,
        position: { x: box.x, y: box.y },
        width: box.width,
        height: box.height,
        draggable: false,
        selectable: false,
        focusable: false,
        data: {
          card: model.cards.get(box.key)!,
          stepKey: box.key,
          label: model.labels.get(box.key)!,
          width: box.width,
          height: box.height,
          tabStop: box.key === tabStop,
          selected: box.key === selected,
          flagged: model.steps.find((at) => at.key === box.key)!.step.flag !== null,
          onPick: pick,
          onArrow,
          onFocusCard: setTabStop,
        },
      })),
    [model, tabStop, selected, pick, onArrow],
  );

  const edges: PlanLinkEdge[] = useMemo(
    () =>
      model.layout.links.map((link) => {
        const lit = selected === link.from || selected === link.to;
        const moves = model.cards.get(link.from)!.moves;
        const colour = lit ? "var(--edge-on)" : moves ? "var(--move)" : "var(--edge)";
        return {
          id: `l${link.from}`,
          type: "link" as const,
          source: `s${link.from}`,
          target: `s${link.to}`,
          sourceHandle: "out",
          targetHandle: "in",
          focusable: false,
          selectable: false,
          markerEnd: { type: MarkerType.ArrowClosed, width: 12, height: 12, color: colour },
          data: { points: link.points, moves, weight: model.weights.get(link.from) ?? 0, lit },
        };
      }),
    [model, selected],
  );

  const open = selected ? model.steps.find((at) => at.key === selected) : undefined;
  const present = LEGEND.filter((category) => [...model.cards.values()].some((card) => card.category === category));
  return (
    <div className="plan-app">
      <header className="plan-bar">
        <h1 className="plan-header" title={view.header}>
          {view.header}
        </h1>
        {model.moves > 0 && (
          <span className="plan-moves">
            <WarningIcon />
            {describeMoves(model.moves)}
          </span>
        )}
        {view.planKind === "explain" && (
          <button type="button" className="text-button" title={PLAN_TEXT["profile-hint"]} onClick={() => vscode.postMessage({ type: "profile" })}>
            {PLAN_TEXT.profile}
          </button>
        )}
        <button type="button" className="text-button" onClick={() => vscode.postMessage({ type: "openRaw" })}>
          {PLAN_TEXT.raw}
        </button>
      </header>
      <div className="plan-body">
        <div className="plan-canvas" onKeyDown={onZoomKey}>
          <p id="plan-help" className="sr-only">
            {PLAN_TEXT.help}
          </p>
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
            minZoom={0.1}
            maxZoom={2}
            onlyRenderVisibleElements={false}
            onPaneClick={() => setSelected(null)}
            aria-label={PLAN_TEXT.diagram}
          >
            <Controls showInteractive={false} position="top-right" fitViewOptions={FIT} />
          </ReactFlow>
        </div>
        {open && (
          <Details
            step={open.step}
            share={model.shares.get(open.key) ?? null}
            onClose={() => setSelected(null)}
            onOpen={() => open.step.location && vscode.postMessage({ type: "open", uri: open.step.location.uri, range: open.step.location.range })}
          />
        )}
      </div>
      <footer className="legend">
        {present.map((category) => (
          <span className="legend-item" key={category}>
            <i className={`swatch swatch-${category}`} />
            {PLAN_TEXT[`legend-${category}` as keyof typeof PLAN_TEXT]}
          </span>
        ))}
      </footer>
    </div>
  );
}
