// The commands a link in a hover card may run. No `vscode` import: unit-tested.

import { SHOW_CHUNK_PLAN_COMMAND } from "./generated/methods";

/**
 * Only these, never every command: a description from a repository's YAML reaches a hover and
 * must not be able to run anything.
 */
export const CARD_COMMANDS: readonly string[] = [SHOW_CHUNK_PLAN_COMMAND];
