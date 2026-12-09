import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { KeyboardEvent } from "react";
import type { GraphColumn } from "../generated/GraphColumn";
import { handleId, HEADER, noteHeight, PROBLEM, ROW, type LaidNode } from "./layout";
import { SlideText } from "./SlideText";

export interface CardData extends Record<string, unknown> {
  laid: LaidNode;
  colour: string;
  centre: boolean;
  pickedColumn: string | null;
  selected: boolean;
  dim: boolean;
  onSelect(id: string): void;
  onOpen(id: string): void;
  onRecentre(id: string): void;
  onPick(id: string, column: string): void;
  onToggle(id: string): void;
  onArrow(id: string, key: string): void;
  onFocusChange(id: string | null): void;
}

export type CardNode = Node<CardData, "card">;

const KIND_WORDS: Record<string, string> = {
  seed: "seed",
  snapshot: "snapshot",
  source: "source",
  relation: "outside the project",
};

function coverageWords(column: GraphColumn): string {
  switch (column.coverage) {
    case "uncertain":
      return "more than one possible origin";
    case "untraced":
      return "not traced";
    case "declared":
      return "declared";
    default:
      return "traced";
  }
}

function Marker({ coverage }: { coverage: string }) {
  if (coverage === "untraced")
    return (
      <svg className="mark mark-untraced" viewBox="0 0 10 10" aria-hidden="true">
        <circle cx="5" cy="5" r="3.5" fill="none" strokeWidth="1.5" />
      </svg>
    );
  if (coverage === "uncertain")
    return (
      <svg className="mark mark-uncertain" viewBox="0 0 10 10" aria-hidden="true">
        <circle cx="5" cy="5" r="3.5" fill="none" strokeWidth="1.5" />
        <path d="M5 1.5 A3.5 3.5 0 0 1 5 8.5 Z" />
      </svg>
    );
  return (
    <svg className="mark mark-traced" viewBox="0 0 10 10" aria-hidden="true">
      <circle cx="5" cy="5" r="3.5" />
    </svg>
  );
}

/** A key on a column of the table's primary key; an empty slot on the others, so names line up. */
export function KeyMark({ on }: { on: boolean }) {
  if (!on) return <span className="key key-none" aria-hidden="true" />;
  return (
    <svg className="key" viewBox="0 0 16 16" aria-hidden="true">
      <circle cx="5.5" cy="10.5" r="3" />
      <path d="M7.6 8.4L13.5 2.5M11.5 4.5l2 2M9.8 6.2l1.5 1.5" />
    </svg>
  );
}

export function NodeCard({ data }: NodeProps<CardNode>) {
  const { laid, colour, centre, pickedColumn } = data;
  const node = laid.node;
  const kind = KIND_WORDS[node.kind];
  const meta = [node.layer, node.kind === "model" ? node.materialization : kind].filter(Boolean).join(" · ");
  const fileName = node.uri ? decodeURIComponent(node.uri.split("/").pop() ?? "") : null;
  const keyed = laid.shown.some((column) => column.primaryKey);

  const onHeadKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      if (node.uri) data.onOpen(node.id);
    } else if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) {
      event.preventDefault();
      data.onArrow(node.id, event.key);
    }
  };

  const classes = ["card", centre && "card-centre", data.selected && "card-selected", data.dim && "card-dim"].filter(Boolean).join(" ");
  return (
    <div className={classes} style={{ "--layer": colour, width: laid.width, height: laid.height } as React.CSSProperties}>
      <Handle type="target" position={Position.Left} id={handleId("in", null)} className="port" style={{ top: HEADER / 2 }} />
      <Handle type="source" position={Position.Right} id={handleId("out", null)} className="port" style={{ top: HEADER / 2 }} />
      <div className="card-head" style={{ height: HEADER }}>
        <button
          type="button"
          className="card-title-button"
          data-node={node.id}
          onClick={() => data.onSelect(node.id)}
          onDoubleClick={() => node.uri && data.onOpen(node.id)}
          onKeyDown={onHeadKey}
          onFocus={() => data.onFocusChange(node.id)}
          onBlur={() => data.onFocusChange(null)}
          aria-label={`${node.display}, ${meta}${centre ? ", centre" : ""}${node.problem ? `, no lineage: ${node.problem}` : ""}`}
          aria-describedby="card-help"
          aria-pressed={data.selected}
          title={fileName ? `${node.display}\nDouble-click or Enter to open ${fileName}` : node.display}
        >
          <SlideText className="card-title" text={node.display} />
          <span className="card-meta">{meta}</span>
        </button>
        {!centre && (
          <button type="button" className="icon-button card-recentre" onClick={() => data.onRecentre(node.id)} aria-label={`Centre the lineage on ${node.display}`} title="Centre here">
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <circle cx="8" cy="8" r="2.5" />
              <circle cx="8" cy="8" r="5.5" fill="none" strokeWidth="1.3" />
            </svg>
          </button>
        )}
      </div>
      {node.problem && (
        <p className="card-problem" style={{ height: PROBLEM }} title={node.problem}>
          {node.problem}
        </p>
      )}
      {laid.shown.length > 0 && (
        <ul className="cols" aria-label={`Columns of ${node.display}`}>
          {laid.shown.map((column) => {
            const lines = laid.noteLines.get(column.name) ?? 0;
            const note = lines > 0 ? column.note : null;
            const picked = centre && pickedColumn === column.name;
            const words = coverageWords(column);
            return (
              <li key={column.name} className={`col${picked ? " col-picked" : ""}`} style={{ height: ROW + noteHeight(lines) }}>
                <Handle type="target" position={Position.Left} id={handleId("in", column.name)} className="port" style={{ top: ROW / 2 }} />
                <Handle type="source" position={Position.Right} id={handleId("out", column.name)} className="port" style={{ top: ROW / 2 }} />
                <button
                  type="button"
                  className="col-button"
                  style={{ height: ROW }}
                  onClick={() => data.onPick(node.id, column.name)}
                  aria-current={picked ? "true" : undefined}
                  aria-label={`${column.name}${column.primaryKey ? ", primary key" : ""}${column.dataType ? `, ${column.dataType}` : ""}, ${words}${column.note ? `: ${column.note}` : ""}. Show its path`}
                  title={column.note ? `${column.name}: ${column.note}` : `Show the path of ${column.name}${column.primaryKey ? " (primary key)" : ""}`}
                >
                  <Marker coverage={column.coverage} />
                  {keyed && <KeyMark on={column.primaryKey} />}
                  <SlideText className="col-name" text={column.name} />
                  {column.dataType && <span className="col-type">{column.dataType}</span>}
                </button>
                {note && (
                  <span className="col-note" style={{ height: noteHeight(lines), WebkitLineClamp: lines }} title={note}>
                    {note}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {laid.collapsible && (
        <button type="button" className="card-toggle" aria-expanded={laid.expanded} onClick={() => data.onToggle(node.id)}>
          <svg viewBox="0 0 16 16" aria-hidden="true" className={laid.expanded ? "chev chev-open" : "chev"}>
            <path d="M6 4l4 4-4 4" fill="none" strokeWidth="1.5" />
          </svg>
          {laid.expanded ? "Hide columns" : `${node.columns.length} ${node.columns.length === 1 ? "column" : "columns"}`}
        </button>
      )}
    </div>
  );
}
