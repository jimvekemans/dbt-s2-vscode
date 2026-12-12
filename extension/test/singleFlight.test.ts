import assert from "node:assert/strict";
import { test } from "node:test";
import { SingleFlight } from "../src/singleFlight";

/** A task whose end the test decides. */
function gated() {
  const gates: Array<() => void> = [];
  const log: string[] = [];
  let running = 0;
  let started = 0;
  let most = 0;
  const flight = new SingleFlight(async () => {
    const n = ++started;
    log.push(`start ${n}`);
    running++;
    most = Math.max(most, running);
    await new Promise<void>((resolve) => gates.push(resolve));
    running--;
    log.push(`end ${n}`);
  });
  return { flight, gates, log, most: () => most };
}

const tick = () => new Promise((resolve) => setImmediate(resolve));

test("a burst of requests costs two runs: the one in flight and one behind it, never two at once", async () => {
  const { flight, gates, log, most } = gated();
  const calls = [flight.run(), flight.run(), flight.run(), flight.run()];
  await tick();
  assert.deepEqual(log, ["start 1"]);
  gates[0]();
  await tick();
  assert.deepEqual(log, ["start 1", "end 1", "start 2"]);
  gates[1]();
  await Promise.all(calls);
  assert.deepEqual(log, ["start 1", "end 1", "start 2", "end 2"]);
  assert.equal(most(), 1);
});

test("a request after the runs ended starts a new one, and a failed run does not stop the next", async () => {
  let calls = 0;
  const flight = new SingleFlight(async () => {
    calls++;
    if (calls === 1) throw new Error("boom");
  });
  await assert.rejects(flight.run(), /boom/);
  await flight.run();
  await flight.run();
  assert.equal(calls, 3);
});
