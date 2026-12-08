import type { Card } from "../../planCards";
import { countCardLines } from "../../planLayout";
import { CategoryIcon, WarningIcon } from "./icons";

/** What a card shows. Its lines add up to the height the layout gave it (`sizeCard`). */
export function CardBody({ card }: { card: Card }) {
  const lines = countCardLines(card);
  const table = card.alias ? `${card.table} AS ${card.alias}` : card.table;
  return (
    <>
      <span className="pc-head">
        <CategoryIcon category={card.category} />
        <span className="pc-title">{card.title}</span>
      </span>
      <span className="pc-engine">{card.engine}</span>
      {table && (
        <span className="pc-table" style={{ height: lines.table * 16, WebkitLineClamp: lines.table }} title={table}>
          {table}
        </span>
      )}
      {card.detail && (
        <span className="pc-detail" style={{ height: lines.detail * 15, WebkitLineClamp: lines.detail }} title={card.detail}>
          {card.detail}
        </span>
      )}
      {card.join && <span className="pc-join">{card.join}</span>}
      {card.rows && <span className="pc-rows">{card.rows}</span>}
      {card.estimate && <span className="pc-estimate">{card.estimate}</span>}
      {card.time && (
        <span className="pc-time">
          <span className="pc-time-text">{card.time.text}</span>
          <span className="pc-bar" aria-hidden="true">
            <span className="pc-bar-fill" style={{ width: `${card.time.share > 0 ? Math.max(3, card.time.share * 100) : 0}%` }} />
          </span>
        </span>
      )}
      {card.sent && <span className="pc-sent">{card.sent}</span>}
      {card.banner && (
        <span className="pc-banner">
          <WarningIcon />
          {card.banner}
        </span>
      )}
    </>
  );
}
