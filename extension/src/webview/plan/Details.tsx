import { describeDetails } from "../../planCards";
import { fillText, PLAN_TEXT } from "../../planCards";
import type { PlanStep } from "../../generated/PlanStep";
import { CategoryIcon, WarningIcon } from "./icons";

interface Props {
  step: PlanStep;
  share: number | null;
  onClose(): void;
  onOpen(): void;
}

/** Every value the engine gave for the step: the card shows the few that matter most. */
export function Details({ step, share, onClose, onOpen }: Props) {
  const details = describeDetails(step, share);
  const file = details.location ? decodeURIComponent(details.location.uri.split("/").pop() ?? "") : null;
  return (
    <aside className="details" aria-label={PLAN_TEXT.details}>
      <header className="details-head">
        <CategoryIcon category={details.category} />
        <div className="details-names">
          <h2 className="details-title">{details.title}</h2>
          <p className="details-engine">{details.engine}</p>
        </div>
        <button type="button" className="icon-button" onClick={onClose} aria-label={PLAN_TEXT.close} title={PLAN_TEXT.close}>
          <svg viewBox="0 0 16 16" aria-hidden="true" fill="none" strokeWidth="1.4" strokeLinecap="round">
            <path d="M4 4l8 8M12 4l-8 8" />
          </svg>
        </button>
      </header>
      {details.finding && (
        <p className="details-finding">
          <WarningIcon />
          {details.finding}
        </p>
      )}
      {details.facts.length > 0 && (
        <dl className="facts">
          {details.facts.map((fact) => (
            <div className="fact" key={fact.label}>
              <dt>{fact.label}</dt>
              <dd>{fact.value}</dd>
            </div>
          ))}
        </dl>
      )}
      {file && (
        <button type="button" className="text-button" onClick={onOpen}>
          {fillText(PLAN_TEXT["open-model"], { file })}
        </button>
      )}
      {details.fields.length > 0 && (
        <>
          <h3 className="details-fields-title">{PLAN_TEXT["all-values"]}</h3>
          <dl className="fields">
            {details.fields.map((field) => (
              <div className="field" key={field.name}>
                <dt>{field.name}</dt>
                <dd>{field.value}</dd>
              </div>
            ))}
          </dl>
        </>
      )}
    </aside>
  );
}
