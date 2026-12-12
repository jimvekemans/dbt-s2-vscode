import type { ModifiedKind } from "../../generated/ModifiedKind";

/** Our own marks on a 16 px square, drawn in the colour of the text around them (the Plan view does the same). */
export type IconName =
  | "plus"
  | "trash"
  | "refresh"
  | "folder"
  | "edit"
  | "copy"
  | "check"
  | "info"
  | "warning"
  | "chevron"
  | "play"
  | "flag"
  | "branch"
  | "error"
  | "clock"
  | "circleCheck"
  | "open"
  | "terminal"
  | ModifiedKind;

const PATHS: Record<IconName, string> = {
  plus: "M8 3v10M3 8h10",
  trash: "M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5M6.8 7v3.8M9.2 7v3.8",
  refresh: "M13 8a5 5 0 1 1-1.6-3.7M13.2 2.8v2.9h-2.9",
  folder: "M2 4.5a1 1 0 0 1 1-1h3l1.5 1.5H13a1 1 0 0 1 1 1v5.5a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z",
  edit: "M10.8 3.2l2 2L6.2 11.8 3.2 12.8l1-3z",
  copy: "M6 6h6.5a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1zM10.5 6V4a1 1 0 0 0-1-1H3.5a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1H5",
  check: "M3 8.5l3.2 3.2L13 5",
  info: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 7.4v3.6M8 5.2v.1",
  warning: "M8 2.2L14.2 13H1.8L8 2.2zM8 6.5v3.2M8 11.4v.1",
  chevron: "M6 3.5L10.5 8 6 12.5",
  play: "M5.2 3.4v9.2L12.6 8z",
  flag: "M4 14V2.5M4 3h8l-1.8 2.8L12 8.6H4",
  branch: "M4.5 2.5v11M11.5 5.5a2 2 0 1 0 0-.01M11.5 7.5c0 2.5-2 3.5-7 4",
  error: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM5.9 5.9l4.2 4.2M10.1 5.9l-4.2 4.2",
  clock: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 4.6V8l2.4 1.4",
  circleCheck: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM5.2 8.2l2 2 3.6-4",
  terminal: "M2.5 3.5h11v9h-11zM5 6.5l2 1.5-2 1.5M8.5 10h2.5",
  open: "M9 3h4v4M13 3L7.5 8.5M11.5 9.5v2.5a1 1 0 0 1-1 1h-6a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1H6.5",
  model: "M2.5 4a1.5 1.5 0 0 1 1.5-1.5h8A1.5 1.5 0 0 1 13.5 4v8a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 12zM2.5 6.5h11M6.5 6.5v7",
  source: "M3 4c0-1.1 2.2-2 5-2s5 .9 5 2-2.2 2-5 2-5-.9-5-2zM3 4v8c0 1.1 2.2 2 5 2s5-.9 5-2V4M3 8c0 1.1 2.2 2 5 2s5-.9 5-2",
  seed: "M8 13.5V8M8 8C8 5.5 6.5 4 3.5 4 3.5 6.5 5 8 8 8zM8 9.5c0-2 1.2-3.5 4.5-3.5 0 2-1.2 3.5-4.5 3.5z",
  snapshot: "M2.5 5.5a1 1 0 0 1 1-1h1.6l1-1.5h3.8l1 1.5h1.6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1zM8 10.6a2 2 0 1 0 0-.01",
  test: "M6.5 2.5h3M7 2.5v4L3.6 12.2a1 1 0 0 0 .9 1.5h7a1 1 0 0 0 .9-1.5L9 6.5v-4M5 10h6",
  macro: "M6 3C4.7 3 4.5 3.9 4.5 4.7v1.6c0 .9-.6 1.7-1.5 1.7.9 0 1.5.8 1.5 1.7v1.6C4.5 12.1 4.7 13 6 13M10 3c1.3 0 1.5.9 1.5 1.7v1.6c0 .9.6 1.7 1.5 1.7-.9 0-1.5.8-1.5 1.7v1.6c0 .8-.2 1.7-1.5 1.7",
};

export function Icon({ name, className }: { name: IconName; className?: string }) {
  return (
    <svg className={`icon${className ? ` ${className}` : ""}`} viewBox="0 0 16 16" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
      <path d={PATHS[name]} />
    </svg>
  );
}
