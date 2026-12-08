import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { KeyboardEvent } from "react";
import type { Card } from "../../planCards";
import { CardBody } from "./CardBody";

export interface PlanCardData extends Record<string, unknown> {
  card: Card;
  stepKey: string;
  label: string;
  width: number;
  height: number;
  /** The one card Tab reaches: arrows go on from it. */
  tabStop: boolean;
  selected: boolean;
  flagged: boolean;
  onPick(key: string): void;
  onArrow(key: string, event: KeyboardEvent<HTMLButtonElement>): void;
  onFocusCard(key: string): void;
}

export type PlanCardNode = Node<PlanCardData, "step">;

export function PlanCard({ data }: NodeProps<PlanCardNode>) {
  const { card, stepKey, width, height } = data;
  const classes = ["pc", `pc-${card.category}`, card.moves && "pc-moves", data.flagged && "pc-flagged", data.selected && "pc-selected"].filter(Boolean).join(" ");
  return (
    <div className={classes} style={{ width, height }}>
      <Handle type="target" position={Position.Bottom} id="in" className="pport" />
      <Handle type="source" position={Position.Top} id="out" className="pport" />
      <button
        type="button"
        className="pc-button"
        data-step={stepKey}
        tabIndex={data.tabStop ? 0 : -1}
        aria-label={data.label}
        aria-pressed={data.selected}
        aria-describedby="plan-help"
        onClick={() => data.onPick(stepKey)}
        onFocus={() => data.onFocusCard(stepKey)}
        onKeyDown={(event) => data.onArrow(stepKey, event)}
      >
        <CardBody card={card} />
      </button>
    </div>
  );
}
