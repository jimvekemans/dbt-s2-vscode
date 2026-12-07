// What a rename leaves to the user, in words: the message after the change and the places
// its Show lists.

import type { ChangePlacesParams } from "./generated/ChangePlacesParams";
import type { TextRange } from "./generated/TextRange";

export const SHOW = "Show";

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** `Renamed. 1 place to change by hand, 1 to look at.`; undefined when nothing is left. */
export function renamedMessage(places: ChangePlacesParams): string | undefined {
  const byHand = places.byHand.length;
  const lookAt = places.lookAt.length;
  if (byHand > 0 && lookAt > 0) return `Renamed. ${count(byHand, "place", "places")} to change by hand, ${lookAt} to look at.`;
  if (byHand > 0) return `Renamed. ${count(byHand, "place", "places")} to change by hand.`;
  if (lookAt > 0) return `Renamed. ${count(lookAt, "place", "places")} to look at.`;
  if (places.notes.length > 0) return `Renamed. ${places.notes.join(" ")}`;
  return undefined;
}

export interface PlaceItem {
  label: string;
  description: string;
  detail: string;
  uri?: string;
  range?: TextRange;
}

/** The places to change by hand, then those to look at, then what to do after the rename. */
export function placeItems(places: ChangePlacesParams): PlaceItem[] {
  return [
    ...places.byHand.map((p) => ({ label: p.place, description: "change by hand", detail: p.reason, uri: p.uri, range: p.range })),
    ...places.lookAt.map((p) => ({ label: p.place, description: "look at", detail: p.reason, uri: p.uri, range: p.range })),
    ...places.notes.map((note) => ({ label: "After the rename", description: "", detail: note })),
  ];
}

/** A change of a document, as the editor reports it: in the text before the change. */
export interface SeenChange {
  path: string;
  line: number;
  character: number;
  text: string;
}

/** Whether the change seen is one of the planned edits: the editor made the change. */
export function isPlannedEdit(places: ChangePlacesParams, pathOf: (uri: string) => string, seen: SeenChange): boolean {
  return places.edits.some(
    (edit) =>
      pathOf(edit.uri) === seen.path &&
      edit.newText === seen.text &&
      edit.range.start.line === seen.line &&
      edit.range.start.character === seen.character,
  );
}

/** Whether a file rename seen is one the change planned. */
export function isPlannedRename(places: ChangePlacesParams, pathOf: (uri: string) => string, oldPath: string, newPath: string): boolean {
  return places.renamedFiles.some((rename) => pathOf(rename.oldUri) === oldPath && pathOf(rename.newUri) === newPath);
}
