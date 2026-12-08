import { MarkerType } from "@xyflow/react";
import type { PlanModel } from "../../planModel";
import type { PlanLinkEdge } from "./PlanLink";

/** One link for each step, from it to the step it feeds; those of the selected step light up. */
export function drawLinks(model: PlanModel, selected: string | null): PlanLinkEdge[] {
  return model.layout.links.map((link) => {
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
  });
}
