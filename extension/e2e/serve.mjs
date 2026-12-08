// A static file server on 127.0.0.1 for the download scenario: the release folder, as GitHub would
// serve it. Every request is appended to a log, which the suite reads.
import * as fs from "node:fs";
import * as http from "node:http";
import * as path from "node:path";
import { pipeline } from "node:stream";

/** `delayMs` is waited before each .gz answers, so that a download is still running when the suite looks. */
export function serve({ root, port, delayMs = 0, log }) {
  const base = path.resolve(root);
  const started = Date.now();
  const server = http.createServer((req, res) => {
    const pathname = decodeURIComponent(new URL(req.url, "http://127.0.0.1").pathname);
    const note = (status) => fs.appendFileSync(log, `${Date.now() - started} ${req.method} ${pathname} ${status}\n`);
    const file = path.join(base, pathname);
    if (!file.startsWith(base + path.sep)) {
      note(403);
      return res.writeHead(403).end();
    }
    fs.stat(file, (error, stat) => {
      if (error || !stat.isFile()) {
        note(404);
        return res.writeHead(404).end("not found");
      }
      setTimeout(() => {
        note(200);
        res.writeHead(200, { "content-type": "application/octet-stream", "content-length": stat.size });
        if (req.method === "HEAD") return res.end();
        pipeline(fs.createReadStream(file), res, () => {});
      }, file.endsWith(".gz") ? delayMs : 0);
    });
  });
  return new Promise((resolve, reject) => server.once("error", reject).listen(port, "127.0.0.1", () => resolve(server)));
}
