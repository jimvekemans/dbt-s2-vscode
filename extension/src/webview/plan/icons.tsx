import type { Category } from "../../planCards";

/** Our own marks, drawn on a 16 px square in the colour of the text around them. */
export function CategoryIcon({ category }: { category: Category }) {
  return (
    <svg className="pc-icon" viewBox="0 0 16 16" aria-hidden="true" fill="none" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
      {category === "read" && (
        <>
          <ellipse cx="8" cy="4" rx="5" ry="2" />
          <path d="M3 4v8c0 1.1 2.2 2 5 2s5-.9 5-2V4M3 8c0 1.1 2.2 2 5 2s5-.9 5-2" />
        </>
      )}
      {category === "join" && (
        <>
          <circle cx="5.8" cy="8" r="3.6" />
          <circle cx="10.2" cy="8" r="3.6" />
        </>
      )}
      {category === "group" && (
        <>
          <rect x="2.5" y="2.5" width="11" height="11" rx="2" />
          <path d="M5.5 6h5M5.5 8h5M5.5 10h5" />
        </>
      )}
      {category === "shape" && <path d="M2 3.5h12M4.5 8h7M7 12.5h2" />}
      {category === "move" && <path d="M2 5.5h10M9.5 3l2.5 2.5L9.5 8M14 10.5H4M6.5 8L4 10.5 6.5 13" />}
      {category === "other" && <circle cx="8" cy="8" r="2.5" />}
    </svg>
  );
}

export function WarningIcon() {
  return (
    <svg className="pc-warning" viewBox="0 0 16 16" aria-hidden="true" fill="none" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
      <path d="M8 2.2L14.2 13H1.8L8 2.2zM8 6.5v3.2M8 11.4v.1" />
    </svg>
  );
}
