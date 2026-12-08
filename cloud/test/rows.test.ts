// What a small commit costs in rows written (history-and-sync.md §1.3): rows are what Durable
// Objects' SQLite bills, so a statement that starts writing on every request shows here first.
import { describe, expect, it } from "vitest";
import { encodeBatch } from "../shared/api";
import { encodeCommit, encodeTree, objectSha } from "../shared/objects";
import { accountStub, call, commit, enc, inDO, libraryStub, move, newLibrary, signIn, userOf } from "./helpers";

/** Counts the rows each statement of the object `o` writes, by statement. */
function counted(o: any, tally: Map<string, number>) {
  const sql = o.sql ?? o.ctx.storage.sql;
  const exec = sql.exec.bind(sql);
  sql.exec = (q: string, ...a: unknown[]) => {
    const c = exec(q, ...a);
    if (c.rowsWritten) { const k = q.replace(/\s+/g, " ").slice(0, 60); tally.set(k, (tally.get(k) ?? 0) + c.rowsWritten); }
    return c;
  };
  // An alarm is a write too (a row of the object's own).
  const storage = o.ctx?.storage ?? o.state?.storage;
  if (storage) { const set = storage.setAlarm.bind(storage); storage.setAlarm = (at: number) => { tally.set("setAlarm", (tally.get("setAlarm") ?? 0) + 1); return set(at); }; }
}

describe("rows written", () => {
  it("a one-file edit, as the app pushes it (missing, upload, head), writes at most 16 rows in the objects, the history index's included (in D1 only the libraries row)", async () => {
    const t = await signIn("rows@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t);
    let parent = await commit(t, { "a.md": "a", "b.md": "b" }, null);
    await move(t, lib, null, parent);
    const tally = new Map<string, number>();
    await inDO(accountStub(user), (o) => counted(o, tally));
    await inDO(libraryStub(lib), (o) => counted(o, tally));
    const n = 10, other = await objectSha("blob", enc.encode("b"));
    for (let i = 0; i < n; i++) {
      const b = enc.encode(`edit ${i}`), bs = await objectSha("blob", b);
      const tr = encodeTree([{ name: "a.md", kind: "file", sha: bs, size: b.length }, { name: "b.md", kind: "file", sha: other, size: 1 }]), ts = await objectSha("tree", tr);
      const c = encodeCommit({ v: 1, tree: ts, parent, device: "d", device_name: "Mac", time: 1764000000000 + i, message: "m", enc: "none", format: 6, app: "test" }), cs = await objectSha("commit", c);
      expect((await call(t, "POST", "/v1/objects/missing", { shas: [bs, ts, cs] })).status).toBe(200);
      expect((await call(t, "POST", "/v1/objects/upload", encodeBatch([[bs, "blob", b], [ts, "tree", tr], [cs, "commit", c]]))).status).toBe(200);
      parent = (await move(t, lib, parent, cs)).commit;
    }
    const per = [...tally.values()].reduce((a, b) => a + b, 0) / n;
    // Three new objects (a row and two index entries each), marking them committed, the log's row
    // and its index: 14. The rate limit and the collection's flag write once, not per request.
    expect(per, JSON.stringify([...tally])).toBeLessThanOrEqual(16);
  });
});
