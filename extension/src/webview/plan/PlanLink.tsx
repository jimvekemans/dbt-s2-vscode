import { BaseEdge, type Edge, type EdgeProps } from "@xyflow/react";
import type { Point } from "../../planLayout";
import { roundedPath } from "../RoutedEdge";

export interface PlanLinkData extends Record<string, unknown> {
  points: Point[];
  /** The rows cross between leaves. */
  moves: boolean;
  /** 0 to 1: how many rows, on a scale of digits. */
  weight: number;
  lit: boolean;
}

export type PlanLinkEdge = Edge<PlanLinkData, "link">;

export function PlanLink({ data, markerEnd }: EdgeProps<PlanLinkEdge>) {
  if (!data) return null;
  const classes = ["link", data.moves && "link-moves", data.lit && "link-lit"].filter(Boolean).join(" ");
  return <BaseEdge path={roundedPath(data.points, 10)} markerEnd={markerEnd} className={classes} style={{ strokeWidth: 1.5 + 2.5 * data.weight }} />;
}
