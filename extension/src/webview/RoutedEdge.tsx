import { BaseEdge, EdgeLabelRenderer, getBezierPath, type Edge, type EdgeProps } from "@xyflow/react";
import type { TextRange } from "../generated/TextRange";
import type { LaidEdge, Point } from "./layout";

export interface RoutedData extends Record<string, unknown> {
  laid: LaidEdge;
  highlight: boolean;
  dim: boolean;
  /** Opens the model where the label's transformation is written. */
  onOpenAt(uri: string, range: TextRange): void;
}

/** `orders.sql:12`: the file and the line, from 1. */
export function placeText(uri: string, line: number): string {
  const name = uri.replace(/[?#][\s\S]*$/, "").split("/").pop() ?? "";
  let shown = name;
  try {
    shown = decodeURIComponent(name);
  } catch {
    // Shown as it is.
  }
  return `${shown}:${line + 1}`;
}

/** What the tooltip of a label says: what the transformation is, and where a click goes. */
export function labelTitle(laid: Pick<LaidEdge, "edge">, text: string): string {
  const at = laid.edge.at;
  const column = laid.edge.to.column ?? laid.edge.from.column ?? "";
  if (!at) return text;
  const where = placeText(at.uri, at.range.start.line);
  return laid.edge.kind === "rows" ? `${laid.edge.from.column} ${text}: open ${where}` : `${column} ${text}: open ${where}`;
}

export type RoutedEdgeType = Edge<RoutedData, "routed">;

/** An orthogonal polyline with rounded corners. */
export function roundedPath(points: Point[], radius = 8): string {
  if (points.length === 0) return "";
  let d = `M ${points[0].x} ${points[0].y}`;
  for (let i = 1; i < points.length - 1; i++) {
    const prev = points[i - 1];
    const here = points[i];
    const next = points[i + 1];
    const inLen = Math.hypot(here.x - prev.x, here.y - prev.y);
    const outLen = Math.hypot(next.x - here.x, next.y - here.y);
    const r = Math.min(radius, inLen / 2, outLen / 2);
    if (r < 0.5) {
      d += ` L ${here.x} ${here.y}`;
      continue;
    }
    const a = { x: here.x - ((here.x - prev.x) / inLen) * r, y: here.y - ((here.y - prev.y) / inLen) * r };
    const b = { x: here.x + ((next.x - here.x) / outLen) * r, y: here.y + ((next.y - here.y) / outLen) * r };
    d += ` L ${a.x} ${a.y} Q ${here.x} ${here.y} ${b.x} ${b.y}`;
  }
  const last = points[points.length - 1];
  return `${d} L ${last.x} ${last.y}`;
}

export function RoutedEdge(props: EdgeProps<RoutedEdgeType>) {
  const { data, markerEnd } = props;
  if (!data) return null;
  const { laid, highlight, dim } = data;
  const path =
    laid.points.length >= 2
      ? roundedPath(laid.points)
      : getBezierPath({
          sourceX: props.sourceX,
          sourceY: props.sourceY,
          sourcePosition: props.sourcePosition,
          targetX: props.targetX,
          targetY: props.targetY,
          targetPosition: props.targetPosition,
        })[0];
  const classes = ["edge", laid.rowUse && "edge-rows", laid.edge.kind === "model" && "edge-model", highlight && "edge-on", dim && "edge-dim"]
    .filter(Boolean)
    .join(" ");
  return (
    <>
      <BaseEdge path={path} markerEnd={markerEnd} className={classes} />
      {laid.label && (
        <EdgeLabelRenderer>
          {(() => {
            const label = laid.label;
            const classes = `edge-label${laid.rowUse ? " edge-label-rows" : ""}${highlight ? " edge-label-on" : ""}${dim ? " edge-label-dim" : ""}`;
            const style = { transform: `translate(${label.x}px, ${label.y}px)`, width: label.width, height: label.height };
            const at = laid.edge.at;
            if (!at) {
              return (
                <div className={classes} style={style}>
                  {label.text}
                </div>
              );
            }
            const title = labelTitle(laid, label.text);
            return (
              <button type="button" className={`${classes} edge-label-link nodrag nopan`} style={style} title={title} aria-label={title} onClick={() => data.onOpenAt(at.uri, at.range)}>
                {label.text}
              </button>
            );
          })()}
        </EdgeLabelRenderer>
      )}
    </>
  );
}
