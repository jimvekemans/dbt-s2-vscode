import { MarkerType } from "@xyflow/react";
import type { PlanModel } from "../../planModel";
import type { PlanLinkEdge } from "./PlanLink";

/** In screen units: an arrowhead sized by the stroke would grow and shrink with the link it ends. */
const ARROWHEAD = { type: MarkerType.ArrowClosed, width: 24, height: 24, markerUnits: "userSpaceOnUse" } as const;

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
      markerEnd: { ...ARROWHEAD, color: colour },
      data: { points: link.points, moves, lit },
    };
  });
}
