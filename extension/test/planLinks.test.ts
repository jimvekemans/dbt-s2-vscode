import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { EdgeProps } from "@xyflow/react";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PlanStep } from "../src/generated/PlanStep";
import { gatherSteps } from "../src/planCards";
import { buildModel } from "../src/planModel";
import { drawLinks } from "../src/webview/plan/links";
import { PlanLink, type PlanLinkEdge } from "../src/webview/plan/PlanLink";

// Runs as out/test/planLinks.test.mjs.
const GOLDENS = new URL("../../../server/fixtures/live/goldens/", import.meta.url);
const recorded = (name: string) => JSON.parse(fs.readFileSync(fileURLToPath(new URL(name, GOLDENS)), "utf8")) as PlanStep[];
const plans = { explained: recorded("plan_steps_explain.json"), profiled: recorded("plan_steps_profile.json") };

/** The stroke width the link is drawn with, read from the markup the diagram renders. */
function strokeOf(edge: PlanLinkEdge): number {
  const markup = renderToStaticMarkup(createElement(PlanLink, { data: edge.data, markerEnd: "url(#head)" } as unknown as EdgeProps<PlanLinkEdge>));
  const width = /stroke-width:\s*([\d.]+)/.exec(markup);
  assert.ok(width, `${edge.id} has a stroke width: ${markup}`);
  return Number(width[1]);
}

/** How big the arrowhead is on screen: an SVG marker scales with the stroke unless it is set in user units. */
function headOf(edge: PlanLinkEdge): { width: number; height: number } {
  const { width = 0, height = 0, markerUnits } = edge.markerEnd as { width?: number; height?: number; markerUnits?: string };
  const scale = markerUnits === "userSpaceOnUse" ? 1 : strokeOf(edge);
  return { width: width * scale, height: height * scale };
}

for (const [name, plan] of Object.entries(plans)) {
  test(`every_link_of_the_${name}_plan_is_as_wide_and_every_arrowhead_as_big_whatever_rows_it_carries`, () => {
    const rows = gatherSteps(plan).map((at) => at.step.actualRows ?? at.step.estimatedRows ?? at.step.table?.estimatedRows ?? 0).filter((n) => n > 0);
    assert.ok(Math.max(...rows) >= 1000 * Math.min(...rows), "the plan carries very different row counts");
    for (const selected of [null, "0", "0.0"]) {
      const edges = drawLinks(buildModel(plan), selected);
      assert.equal(edges.length, 11, "one link for each step but the answer");
      assert.equal(new Set(edges.map(strokeOf)).size, 1, `one stroke width (selected ${selected}): ${edges.map(strokeOf)}`);
      assert.equal(new Set(edges.map((edge) => JSON.stringify(headOf(edge)))).size, 1, "one arrowhead size");
      const shapes = edges.map((edge) => ({ ...(edge.markerEnd as object), color: undefined }));
      assert.equal(new Set(shapes.map((shape) => JSON.stringify(shape))).size, 1, "one marker, whatever its colour");
    }
  });
}

test("the_link_of_a_step_that_moves_rows_and_the_links_of_the_selected_step_keep_their_colours", () => {
  const model = buildModel(plans.explained);
  const edges = drawLinks(model, "0");
  const colourOf = (edge: PlanLinkEdge) => (edge.markerEnd as { color: string }).color;
  const [lit, rest] = [edges.filter((edge) => edge.data?.lit), edges.filter((edge) => !edge.data?.lit)];
  assert.equal(lit.length, 1, "the answer is fed by one step");
  assert.deepEqual(lit.map(colourOf), ["var(--edge-on)"]);
  assert.equal(rest.filter((edge) => edge.data?.moves).length, model.moves, "a link for each step that moves rows");
  assert.ok(rest.every((edge) => colourOf(edge) === (edge.data?.moves ? "var(--move)" : "var(--edge)")));
});
