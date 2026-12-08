import { BaseEdge, type Edge, type EdgeProps } from "@xyflow/react";
import type { Point } from "../../planLayout";
import { roundedPath } from "../RoutedEdge";

export interface PlanLinkData extends Record<string, unknown> {
  points: Point[];
  /** The rows cross between leaves. */
  moves: boolean;
  lit: boolean;
}

export type PlanLinkEdge = Edge<PlanLinkData, "link">;

/** The rows are on the cards: a link says what feeds what, so none is drawn heavier than another. */
const LINK_WIDTH = 2;

export function PlanLink({ data, markerEnd }: EdgeProps<PlanLinkEdge>) {
  if (!data) return null;
  const classes = ["link", data.moves && "link-moves", data.lit && "link-lit"].filter(Boolean).join(" ");
  return <BaseEdge path={roundedPath(data.points, 10)} markerEnd={markerEnd} className={classes} style={{ strokeWidth: LINK_WIDTH }} />;
}
