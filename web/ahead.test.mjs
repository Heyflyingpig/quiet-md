// node --test web/ahead.test.mjs: fetchAll (ahead.js) against a local server that answers in
// pieces, slowly or not at all.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { fetchAll } from "./ahead.js";

// Only the two give-up tests run on the short stall time; the rest wait far longer than any runner
// pauses (Windows CI stalled past 300 ms on a whole answer), so a slow machine can't fail them.
const STALL = 300, PATIENT = 10000;
// A timer can fire a hair before Date.now() says the time is up (299.6 ms seen on Linux CI).
const EARLY = 25;
// /slow: pieces GAP apart, the whole (5 gaps) longer than SLOW_STALL, each gap well inside it.
const GAP = 600, SLOW_STALL = 2000;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const server = http.createServer(async (q, r) => {
  if (q.url === "/silent") return; // no headers, ever
  if (q.url === "/missing") { r.writeHead(404); return r.end("no"); }
  r.writeHead(200);
  if (q.url === "/stall") return r.write(Buffer.from([1, 2, 3])); // a first piece, then nothing
  // /slow: pieces GAP apart; /whole: at once.
  for (let i = 0; i < 6; i++) { r.write(Buffer.from([i, i + 10])); if (q.url === "/slow") await wait(GAP); }
  r.end();
}).listen(0, "127.0.0.1");
await new Promise((ok) => server.on("listening", ok));
const url = (p) => `http://127.0.0.1:${server.address().port}${p}`;
// Node's fetch loads itself and connects on first use, past the stall time on a cold Windows runner
// (the first test then read an AbortError): one untimed request first.
await fetch(url("/missing")).then((r) => r.arrayBuffer());
after(() => { server.closeAllConnections(); server.close(); });
const timed = async (p, stall) => { const t = Date.now(); try { return [await fetchAll(url(p), { method: "POST", body: "{}" }, stall), Date.now() - t]; } catch (e) { return [e, Date.now() - t]; } };

test("an answer comes whole, its pieces in order", async () => {
  const [body] = await timed("/whole", PATIENT);
  assert.deepEqual([...body], [0, 10, 1, 11, 2, 12, 3, 13, 4, 14, 5, 15]);
});

test("an answer slower than the stall time in all still comes, as long as bytes keep coming", async () => {
  const [body, ms] = await timed("/slow", SLOW_STALL);
  assert.ok(ms > SLOW_STALL, `${ms} ms`);
  assert.equal(body.length, 12);
});

test("a body that stops coming is given up after the stall time", async () => {
  const [e, ms] = await timed("/stall", STALL);
  assert.equal(e.name, "AbortError");
  assert.ok(ms >= STALL - EARLY && ms < PATIENT, `${ms} ms`);
});

test("a server that never answers is given up after the stall time", async () => {
  const [e, ms] = await timed("/silent", STALL);
  assert.equal(e.name, "AbortError");
  assert.ok(ms >= STALL - EARLY && ms < PATIENT, `${ms} ms`);
});

test("an error status gives nothing, at once", async () => {
  const [body, ms] = await timed("/missing", PATIENT);
  assert.equal(body, null);
  assert.ok(ms < PATIENT, `${ms} ms`);
});
