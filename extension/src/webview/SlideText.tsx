import { useRef, useState, type CSSProperties } from "react";

/** How fast a cut-off name slides, in pixels a second: slow enough to read. */
const SPEED = 70;

/**
 * A name that ends in an ellipsis when its box is too narrow, and slides sideways while
 * the pointer is over it, so the rest of it can be read.
 */
export function SlideText({ text, className }: { text: string; className: string }) {
  const box = useRef<HTMLSpanElement>(null);
  const [hidden, setHidden] = useState(0);
  const start = () => {
    const el = box.current;
    if (el) setHidden(Math.max(0, Math.ceil(el.scrollWidth - el.clientWidth)));
  };
  const style =
    hidden > 0 ? ({ "--slide": `${-hidden}px`, "--slide-time": `${Math.round((hidden / SPEED) * 1000)}ms` } as CSSProperties) : undefined;
  return (
    <span ref={box} className={`${className} slide${hidden > 0 ? " slide-on" : ""}`} style={style} onMouseEnter={start} onMouseLeave={() => setHidden(0)}>
      <span className="slide-text">{text}</span>
    </span>
  );
}
