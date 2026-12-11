// One step into the VS Code that control.cjs listens in: ctl.cjs <step> [argument]...
// Prints the answer; exits 1 when the step failed.

const [step, ...args] = process.argv.slice(2);
const port = process.env.E2E_CONTROL_PORT ?? "9230";

fetch(`http://127.0.0.1:${port}/`, { method: "POST", body: JSON.stringify({ op: step, args }) })
  .then((response) => response.json())
  .then((reply) => {
    console.log(reply.text);
    process.exit(reply.ok ? 0 : 1);
  })
  .catch((error) => {
    console.error(`no answer from VS Code on port ${port}: ${error.cause?.code ?? error.message}`);
    process.exit(2);
  });
