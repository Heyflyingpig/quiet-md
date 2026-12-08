// The history index in the library's Durable Object (versions.ts, history-and-sync.md §1.3): copied once
// from D1, where it was before, and a version written once however many commits carry it.
import { describe, expect, it } from "vitest";
import * as versions from "../api/src/versions";
import { E, call, commit, inDO, libraryStub, move, newLibrary, signIn } from "./helpers";

const X = "a".repeat(64), Y = "b".repeat(64);
const history = async (t: string, lib: string, path: string) => ((await (await call(t, "POST", `/v1/libraries/${lib}/history`, { path })).json()) as any).versions;

describe("the history index", () => {
  it("comes over from D1 once, the same contents in a row shown as one version", async () => {
    const t = await signIn("versions@example.com");
    const lib = await newLibrary(t);
    const ins = E.DB.prepare("INSERT INTO file_versions (library_id, path, seq, commit_sha, sha, size, time, device_name) VALUES (?, ?, ?, ?, ?, ?, ?, ?)");
    await E.DB.batch([ins.bind(lib, "a.md", 1, "c1", X, 1, 1000, "Mac"), ins.bind(lib, "a.md", 2, "c2", X, 1, 2000, "Mac"), ins.bind(lib, "a.md", 3, "c3", Y, 2, 3000, "iPhone"), ins.bind("other", "a.md", 1, "o1", Y, 2, 1000, "Mac")]);
    expect((await history(t, lib, "a.md")).map((v: any) => v.commit)).toEqual(["c3", "c1"]);
    expect(await inDO(libraryStub(lib), (o) => o.sql.exec("SELECT COUNT(*) AS n FROM file_versions").one().n)).toBe(3);
    // Copied once: rows D1 gets afterwards (an older Worker's) are not read.
    await ins.bind(lib, "b.md", 4, "c4", X, 1, 4000, "Mac").run();
    expect(await history(t, lib, "b.md")).toEqual([]);
    // New commits write here, and D1 no more.
    await move(t, lib, null, await commit(t, { "b.md": "b" }, null));
    expect((await history(t, lib, "b.md")).length).toBe(1);
    expect((await E.DB.prepare("SELECT COUNT(*) AS n FROM file_versions WHERE library_id = ?").bind(lib).first()).n).toBe(4);
  });

  it("lists every commit that changed a file: A → B → back to A (restored) → B again is four versions", async () => {
    const t = await signIn("versions3@example.com");
    const lib = await newLibrary(t);
    const a1 = await commit(t, { "a.md": "A", "o.md": "1" }, null, 1000);
    let h = await move(t, lib, null, a1);
    h = await move(t, lib, h.commit, await commit(t, { "a.md": "B", "o.md": "1" }, h.commit, 2000));
    const r = await call(t, "POST", `/v1/libraries/${lib}/restore`, { commit: a1 });
    expect(r.status).toBe(200);
    h = (await r.json()) as any;
    // A commit that leaves a.md as it is (another file changed) is no version of it.
    h = await move(t, lib, h.commit, await commit(t, { "a.md": "A", "o.md": "2" }, h.commit, 3000));
    await move(t, lib, h.commit, await commit(t, { "a.md": "B", "o.md": "2" }, h.commit, 4000));
    const v = await history(t, lib, "a.md");
    expect(v.map((x: any) => x.size)).toEqual([1, 1, 1, 1]);
    expect(v.length).toBe(4);
    expect(new Set(v.map((x: any) => x.commit)).size).toBe(4);
    expect(v[0].sha).toBe(v[2].sha);
    expect(v[1].sha).toBe(v[3].sha);
    expect(v[0].sha).not.toBe(v[1].sha);
    expect((await history(t, lib, "o.md")).length).toBe(2);
  });

  it("writes a version only when a path's contents change", async () => {
    const t = await signIn("versions2@example.com");
    const lib = await newLibrary(t);
    await move(t, lib, null, await commit(t, { "a.md": "a" }, null));
    const n = await inDO(libraryStub(lib), (o) => {
      versions.record(o.sql, 10, "c10", 1, "Mac", [{ path: "a.md", sha: X, size: 1 }, { path: "gone.md", sha: null, size: 0 }]);
      versions.record(o.sql, 11, "c11", 2, "Mac", [{ path: "a.md", sha: X, size: 1 }]);
      versions.record(o.sql, 12, "c12", 3, "Mac", [{ path: "a.md", sha: null, size: 0 }]);
      versions.record(o.sql, 13, "c13", 4, "Mac", [{ path: "a.md", sha: null, size: 0 }]);
      return o.sql.exec("SELECT path, seq FROM file_versions ORDER BY path, seq").toArray().map((r: any) => `${r.path}@${r.seq}`);
    });
    // A removal of a path never written says nothing either.
    expect(n).toEqual(["a.md@1", "a.md@10", "a.md@12"]);
  });
});
