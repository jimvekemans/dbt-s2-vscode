// Who may speak to the control channel (control.cjs): only ctl.cjs, which has the token in a file beside the logs.
// A web page in the user's browser can POST to 127.0.0.1 too, but it cannot send this header or a JSON content
// type without a preflight, and it cannot read the token. No `vscode` here: unit-tested.

const MAX_BODY_BYTES = 1024 * 1024;
const TOKEN_HEADER = "x-control-token";

/** Why a request is refused, or undefined when it may be answered. */
function refusal(headers, token, port) {
  if (!token || headers[TOKEN_HEADER] !== token) return "the control token is missing or wrong";
  // A page that reaches 127.0.0.1 through a name of its own (DNS rebinding) sends that name as Host.
  if (headers.host !== `127.0.0.1:${port}` && headers.host !== `localhost:${port}`) return "unexpected Host";
  if (!/^application\/json\b/i.test(headers["content-type"] ?? "")) return "the content type is not application/json";
  return undefined;
}

module.exports = { MAX_BODY_BYTES, TOKEN_HEADER, refusal };
