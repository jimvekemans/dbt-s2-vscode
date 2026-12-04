import { BaseEdge, EdgeLabelRenderer, getBezierPath, type Edge, type EdgeProps } from "@xyflow/react";
import type { LaidEdge, Point } from "./layout";

export interface RoutedData extends Record<string, unknown> {
  laid: LaidEdge;
  highlight: boolean;
  dim: boolean;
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
          <div
            className={`edge-label${laid.rowUse ? " edge-label-rows" : ""}${highlight ? " edge-label-on" : ""}${dim ? " edge-label-dim" : ""}`}
            style={{
              transform: `translate(${laid.label.x}px, ${laid.label.y}px)`,
              width: laid.label.width,
              height: laid.label.height,
            }}
          >
            {laid.label.text}
          </div>
        </EdgeLabelRenderer>
      )}
    </>
  );
}
