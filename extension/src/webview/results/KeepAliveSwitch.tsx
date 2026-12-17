import { keepAliveTitle } from "../../queries";

/** Keep alive of the open query: no time limit while it runs, and how its next run starts. It says on or off, and Space or Enter flips it. */
export function KeepAliveSwitch({ on, timeoutSeconds, onToggle }: { on: boolean; timeoutSeconds: number; onToggle(on: boolean): void }) {
  return (
    <button type="button" role="switch" aria-checked={on} className="switch" title={keepAliveTitle(timeoutSeconds)} onClick={() => onToggle(!on)}>
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span>Keep alive</span>
    </button>
  );
}
