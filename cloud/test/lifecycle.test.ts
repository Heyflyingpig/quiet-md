// Restore, deleting and bringing back libraries, garbage collection and
// thinning, exports, and deleting an account, end to end in workerd,
// with tenancy checked at each step.
import { SELF, createExecutionContext, createScheduledController, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import worker from "../api/src/index";
import { thin } from "../api/src/library";
import { wallClock, zoneOf, type Zone } from "../api/src/zip";
import { P, type Export } from "../shared/api";
import { decodeCommit, objectSha } from "../shared/objects";
import { DAY, E, accountStub, call, commit, age, drain, enc, eventually, gcDone, inDO, libraryStub, move, newLibrary, noJob, put, readZip, signIn, userOf } from "./helpers";

async function cron() {
  const ctx = createExecutionContext();
  await worker.scheduled(createScheduledController({ scheduledTime: Date.now(), cron: "23 * * * *" }), E, ctx);
  await waitOnExecutionContext(ctx);
}

/** Rows of a Durable Object's table; none when its storage was wiped. */
const rows = (stub: unknown, table: string) => inDO(stub, (_o, s) => {
  const has = s.storage.sql.exec("SELECT COUNT(*) AS n FROM sqlite_master WHERE type = 'table' AND name = ?", table).one().n;
  return has ? s.storage.sql.exec(`SELECT COUNT(*) AS n FROM ${table}`).one().n as number : 0;
});
/** A query on a library's history index, in its Durable Object (versions.ts). */
const fv = (lib: string, q: string, ...args: unknown[]) => inDO(libraryStub(lib), (o) => o.sql.exec(q, ...args).toArray()) as Promise<any[]>;
const r2Keys = async (prefix: string) => (await E.OBJECTS.list({ prefix })).objects.map((o: R2Object) => o.key);
/** Where a blob is kept: R2, or (a small one) the account's SQLite. */
const held = async (user: string, sha: string) => [
  ...await r2Keys(`u/${user}/o/${sha}`),
  ...await inDO(accountStub(user), (a) => a.sql.exec("SELECT sha FROM objects WHERE sha = ? AND kind = 'blob' AND bytes IS NOT NULL", sha).toArray().map((r: { sha: string }) => `account:${r.sha}`)),
];

describe("restore", () => {
  it("writes a new commit with the old tree on top of the head", async () => {
    const t = await signIn("restore@example.com");
    const lib = await newLibrary(t);
    const c1 = await commit(t, { "a.md": "one", "b.md": "bee" }, null);
    await move(t, lib, null, c1);
    const c2 = await commit(t, { "a.md": "two" }, c1);
    await move(t, lib, c1, c2);
    const r = await call(t, "POST", `/v1/libraries/${lib}/restore`, { commit: c1 });
    expect(r.status).toBe(200);
    const head = await r.json() as { commit: string; seq: number };
    expect(head.seq).toBe(3);
    const made = decodeCommit(new Uint8Array(await (await call(t, "GET", `/v1/objects/${head.commit}`)).arrayBuffer()));
    const old = decodeCommit(new Uint8Array(await (await call(t, "GET", `/v1/objects/${c1}`)).arrayBuffer()));
    expect(made.tree).toBe(old.tree);
    expect(made.parent).toBe(c2);
    expect(made.device_name).toBe("Mac");
    const log = await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json() as any;
    expect(log.commits.map((c: any) => c.commit)).toEqual([head.commit, c2, c1]);
    // The index and the library's size follow.
    const row = await eventually(async () => (await call(t, "GET", `/v1/libraries/${lib}`)).json() as Promise<any>, (l) => l.head === head.commit);
    expect(row).toMatchObject({ head: head.commit, bytes: 6, files: 2 });
    const hist = await eventually(async () => (await call(t, "POST", `/v1/libraries/${lib}/history`, { path: "b.md" })).json() as Promise<any>, (h) => h.versions.length === 3);
    expect(hist.versions.map((v: any) => v.sha === null)).toEqual([false, true, false]);
    // Restoring to what the head already is changes nothing.
    expect(await (await call(t, "POST", `/v1/libraries/${lib}/restore`, { commit: c1 })).json()).toEqual(head);
  });

  it("only restores commits of that library's history, and only for its owner", async () => {
    const a = await signIn("restore-a@example.com"), b = await signIn("restore-b@example.com");
    const l1 = await newLibrary(a), l2 = await newLibrary(a, "Other");
    const c1 = await commit(a, { "x.md": "x" }, null);
    await move(a, l1, null, c1);
    const o1 = await commit(a, { "y.md": "y" }, null);
    await move(a, l2, null, o1);
    // Another library's commit, though the same account has it.
    expect((await call(a, "POST", `/v1/libraries/${l1}/restore`, { commit: o1 })).status).toBe(404);
    // Another account: neither the library nor its commits.
    expect((await call(b, "POST", `/v1/libraries/${l1}/restore`, { commit: c1 })).status).toBe(404);
    const bl = await newLibrary(b);
    expect((await call(b, "POST", `/v1/libraries/${bl}/restore`, { commit: c1 })).status).toBe(404);
    expect((await call(a, "POST", `/v1/libraries/${l1}/restore`, { commit: "nope" })).status).toBe(400);
  });
});

describe("deleting libraries", () => {
  it("can bring a library back for 30 days, then removes it for good", async () => {
    const a = await signIn("undelete@example.com"), b = await signIn("undelete-b@example.com");
    const user = await userOf(a);
    const lib = await newLibrary(a, "Gone");
    const c1 = await commit(a, { "only-here.md": "unique contents 7f3a" }, null);
    await move(a, lib, null, c1);
    await eventually(async () => (await fv(lib, "SELECT COUNT(*) AS n FROM file_versions"))[0].n, (n) => n === 1);
    expect((await call(a, "DELETE", `/v1/libraries/${lib}`)).status).toBe(200);
    expect(((await (await call(a, "GET", "/v1/libraries")).json()) as any).libraries).toEqual([]);
    const del = (await (await call(a, "GET", "/v1/libraries?deleted=1")).json()) as any;
    expect(del.libraries.map((l: any) => l.id)).toEqual([lib]);
    expect(del.libraries[0].purge_at - del.libraries[0].deleted).toBe(30 * DAY);
    expect((await call(a, "GET", `/v1/libraries/${lib}/head`)).status).toBe(404);
    // Someone else can't bring it back, or see it.
    expect((await call(b, "POST", `/v1/libraries/${lib}/undelete`)).status).toBe(404);
    expect(((await (await call(b, "GET", "/v1/libraries?deleted=1")).json()) as any).libraries).toEqual([]);
    expect((await call(a, "POST", `/v1/libraries/${lib}/undelete`)).status).toBe(200);
    expect(((await (await call(a, "GET", `/v1/libraries/${lib}/head`)).json()) as any).commit).toBe(c1);

    // Deleted 31 days ago: too late to bring back, and the Cron removes it.
    await call(a, "DELETE", `/v1/libraries/${lib}`);
    await E.DB.prepare("UPDATE libraries SET deleted_at = ? WHERE id = ?").bind(Date.now() - 31 * DAY, lib).run();
    expect((await call(a, "POST", `/v1/libraries/${lib}/undelete`)).status).toBe(404);
    await cron();
    await drain(user, noJob("drop"));
    expect(await E.DB.prepare("SELECT COUNT(*) AS n FROM libraries WHERE id = ?").bind(lib).first()).toMatchObject({ n: 0 });
    expect(await rows(libraryStub(lib), "file_versions")).toBe(0);
    expect(await rows(libraryStub(lib), "log")).toBe(0);
    // Its objects go with the collection it books, once past their grace.
    const blob = await objectSha("blob", enc.encode("unique contents 7f3a"));
    expect(await held(user, blob)).toHaveLength(1);
    await age(user, 8 * DAY);
    await drain(user, gcDone);
    expect(await held(user, blob)).toHaveLength(0);
    expect(await accountStub(user).count("objects")).toBe(0);
  });
});

describe("garbage collection", () => {
  it("splits usage into current and history, thins old history and removes what nothing reaches", async () => {
    const t = await signIn("gc@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t);
    const c1 = await commit(t, { "a.md": "first version", "keep.md": "kept" }, null);
    await move(t, lib, null, c1);
    const c2 = await commit(t, { "a.md": "second version", "keep.md": "kept" }, c1);
    await move(t, lib, c1, c2);
    const c3 = await commit(t, { "a.md": "third", "keep.md": "kept" }, c2);
    await move(t, lib, c2, c3);
    // Uploaded but never committed (an upload cut short).
    const stray = await put(t, "blob", enc.encode("stray"));
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);
    let me = (await (await call(t, "GET", "/v1/me")).json()) as any;
    const used = await inDO(accountStub(user), (o) => o.used());
    expect(me.usage.current + me.usage.history).toBe(used);
    // History: the two older a.md blobs, their trees and commits.
    expect(me.usage.history).toBeGreaterThan("first version".length + "second version".length);
    expect(me.usage.current).toBeGreaterThan("third".length + "kept".length);
    expect(await E.DB.prepare("SELECT gc_at FROM users WHERE id = ?").bind(user).first()).not.toMatchObject({ gc_at: null });

    // 40 days ago, the same hour: thinning keeps only the newer of c1 and c2.
    const old = Date.now() - 40 * DAY;
    await inDO(libraryStub(lib), (o) => o.sql.exec("UPDATE log SET at = ? WHERE seq IN (1, 2)", old));
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);
    const log = (await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json()) as any;
    expect(log.commits.map((c: any) => c.commit)).toEqual([c3, c2]);
    expect((await fv(lib, "SELECT COUNT(*) AS n FROM file_versions WHERE seq = 1"))[0]).toMatchObject({ n: 0 });
    // c1's blob is unreachable but young: kept for now.
    const first = await objectSha("blob", enc.encode("first version"));
    expect(await held(user, first)).toHaveLength(1);

    // A week later: gone, with c1 itself; the stray upload too, unless a client was just told it's there.
    await age(user, 8 * DAY);
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: [stray] })).json()).toEqual({ missing: [] });
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);
    expect(await held(user, first)).toHaveLength(0);
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: [first, c1, c2, c3, stray] })).json()).toEqual({ missing: [first, c1] });
    const second = await objectSha("blob", enc.encode("second version"));
    expect(await held(user, second)).toHaveLength(1);
    me = (await (await call(t, "GET", "/v1/me")).json()) as any;
    expect(me.usage.current + me.usage.history).toBe(await inDO(accountStub(user), (o) => o.used()));
    // Everything the head needs still downloads.
    expect((await call(t, "GET", `/v1/objects/${await objectSha("blob", enc.encode("third"))}`)).status).toBe(200);
  });

  it("thins by the rule: everything for 30 days, hourly to a year, daily beyond", () => {
    const now = Date.UTC(2026, 11, 2, 12, 30);
    const H = 3_600_000;
    const at = [now - 1000, now - 5 * DAY, now - 5 * DAY - 1, now - 40 * DAY, now - 40 * DAY - 60_000, now - 40 * DAY - 2 * H, now - 400 * DAY, now - 400 * DAY - 2 * H, now - 401 * DAY];
    const rows = at.map((a, i) => ({ seq: 100 - i, at: a }));
    expect(thin(rows, now)).toEqual({ keep: [100, 99, 98, 97, 95, 94, 92], drop: [96, 93] });
    // The head always stays, however old.
    expect(thin([{ seq: 1, at: 0 }], now)).toEqual({ keep: [1], drop: [] });
  });
});

describe("managing space", () => {
  it("shows where a folder's space goes, and clearing its history frees it at once", async () => {
    const t = await signIn("space@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "Notes");
    const pic = "p".repeat(5000), pic2 = "q".repeat(3000);
    const c1 = await commit(t, { "a.md": "doc", "attachments": { "s.PDF": "pdf" }, ".assets": { "p.png": pic, "q.png": pic2 }, ".quiet": { "trash": { "x": { "old.md": "trashed" } }, "format.json": "{}" } }, null);
    await move(t, lib, null, c1);
    // The pictures' pages went: one picture removed, the page edited.
    const c2 = await commit(t, { "a.md": "doc, edited", "attachments": { "s.PDF": "pdf" }, ".assets": { "q.png": pic2 }, ".quiet": { "trash": { "x": { "old.md": "trashed" } }, "format.json": "{}" } }, c1);
    await move(t, lib, c1, c2);
    // Uploaded and never committed: history (nothing reaches it), not current files.
    await put(t, "blob", enc.encode("stray upload"));
    await eventually(async () => (await fv(lib, "SELECT COUNT(*) AS n FROM file_versions"))[0].n, (n) => n >= 8);
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);

    let sp = (await (await call(t, "GET", "/v1/me/space")).json()) as any;
    expect(sp.libraries).toHaveLength(1);
    const l = sp.libraries[0];
    expect(l.name).toBe("Notes");
    expect(l.kinds.documents).toEqual({ bytes: "doc, edited".length, files: 1 });
    // A vault's `attachments/` counts as attachments as much as `.assets/`.
    expect(l.kinds.attachments).toEqual({ bytes: pic2.length + "pdf".length, files: 2 });
    expect(l.kinds.trash).toEqual({ bytes: "trashed".length, files: 1 });
    expect(l.kinds.other.files).toBe(1);
    expect(l.largest[0]).toEqual({ path: ".assets/q.png", size: pic2.length });
    expect(l.history).toEqual({ bytes: pic.length + "doc".length, files: 2 });
    expect(l.largest_history[0]).toEqual({ path: ".assets/p.png", bytes: pic.length, versions: 1, deleted: true });
    expect(l.largest_history[1]).toMatchObject({ path: "a.md", versions: 1, deleted: false });
    expect(sp.usage.history).toBeGreaterThan(pic.length + "stray upload".length);
    expect(sp.usage.current).toBeLessThan(pic.length);
    // Someone else sees nothing of it, and can't clear it.
    const other = await signIn("space-other@example.com");
    expect(((await (await call(other, "GET", "/v1/me/space")).json()) as any).libraries).toEqual([]);
    expect((await call(other, "POST", `/v1/libraries/${lib}/history/clear`)).status).toBe(404);

    // 清除历史版本: the log is the head alone, the index each file's latest, and what only history
    // held goes in the collection it books, without the week's wait (a few minutes old is enough).
    const removed = await objectSha("blob", enc.encode(pic));
    expect(await held(user, removed)).toHaveLength(1);
    await age(user, 11 * 60_000);
    const fresh = await put(t, "blob", enc.encode("just uploaded, on its way into a commit"));
    sp = (await (await call(t, "POST", `/v1/libraries/${lib}/history/clear`)).json()) as any;
    expect(sp.libraries[0].history).toEqual({ bytes: 0, files: 0 });
    expect(((await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json()) as any).commits.map((c: any) => c.commit)).toEqual([c2]);
    await drain(user, gcDone);
    expect(await held(user, removed)).toHaveLength(0);
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: [fresh, c1, c2] })).json()).toEqual({ missing: [c1] });
    const me = (await (await call(t, "GET", "/v1/me")).json()) as any;
    expect(me.usage.current + me.usage.history).toBe(await inDO(accountStub(user), (o) => o.used()));
    expect(me.usage.history).toBeLessThan(pic.length);
    // The head's files all still download.
    expect((await call(t, "GET", `/v1/objects/${await objectSha("blob", enc.encode(pic2))}`)).status).toBe(200);

    // Let go of minutes after it was written: too young this time, so the collection comes back once it isn't.
    const young = "r".repeat(2000);
    const c3 = await commit(t, { "a.md": "doc, edited", ".assets": { "q.png": pic2, "r.png": young }, ".quiet": { "format.json": "{}" } }, c2);
    await move(t, lib, c2, c3);
    const c4 = await commit(t, { "a.md": "doc, edited", ".assets": { "q.png": pic2 }, ".quiet": { "format.json": "{}" } }, c3);
    await move(t, lib, c3, c4);
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);
    await call(t, "POST", `/v1/libraries/${lib}/history/clear`);
    const settled = (jobs: { name: string; due: number; state: any }[]) => jobs.some((j) => j.name === "gc" && j.state.phase === "start" && j.due > Date.now());
    await drain(user, settled);
    const q = await objectSha("blob", enc.encode(young));
    expect(await held(user, q)).toHaveLength(1);
    const again = ((await accountStub(user).jobs()) as { name: string; due: number }[]).find((j) => j.name === "gc")!;
    expect(again.due - Date.now()).toBeLessThan(15 * 60_000);
    await age(user, 12 * 60_000);
    await drain(user, gcDone);
    expect(await held(user, q)).toHaveLength(0);
  });

  it("lets go of a file deleted more than 30 days ago, though older versions still hold it", async () => {
    const t = await signIn("expire@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "Notes");
    const big = "b".repeat(6000), recent = "r".repeat(4000), shared = "s".repeat(3000);
    const c1 = await commit(t, { "a.md": "doc", "big.png": big, "recent.png": recent, "old.png": shared }, null);
    await move(t, lib, null, c1);
    // big.png and old.png deleted (old.png's contents live on as copy.png), then recent.png.
    const c2 = await commit(t, { "a.md": "doc", "recent.png": recent, "copy.png": shared }, c1);
    await move(t, lib, c1, c2);
    const c3 = await commit(t, { "a.md": "doc", "copy.png": shared }, c2);
    await move(t, lib, c2, c3);
    await eventually(async () => (await fv(lib, "SELECT COUNT(*) AS n FROM file_versions"))[0].n, (n) => n >= 8);
    // c2, which deleted the first two, was 40 days ago (on the server's clock); c3 just now.
    await inDO(libraryStub(lib), (o) => o.sql.exec("UPDATE log SET at = ? - (3 - seq) * ? WHERE seq < 3", Date.now() - 39 * DAY, DAY));
    await age(user, 8 * DAY);
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);

    const sha = (x: string) => objectSha("blob", enc.encode(x));
    expect(await held(user, await sha(big))).toHaveLength(0);
    // Deleted days ago, and reached under another name: both kept.
    expect(await held(user, await sha(recent))).toHaveLength(1);
    expect(await held(user, await sha(shared))).toHaveLength(1);
    // The index forgets the expired files, and nothing else.
    const paths = (await fv(lib, "SELECT DISTINCT path FROM file_versions ORDER BY path")).map((r: any) => r.path);
    expect(paths).toEqual(["a.md", "copy.png", "recent.png"]);
    const me = (await (await call(t, "GET", "/v1/me")).json()) as any;
    expect(me.usage.current + me.usage.history).toBe(await inDO(accountStub(user), (o) => o.used()));
    expect(me.usage.history).toBeLessThan(big.length);
    // The log keeps its commits; c1's tree still loads, and an export with history leaves out what's gone.
    expect(((await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json()) as any).commits).toHaveLength(3);
    let x = await (await call(t, "POST", "/v1/me/export", { history: true })).json() as Export;
    await drain(user, noJob("export"));
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    expect(x.status).toBe("ready");
    const names = [...readZip(new Uint8Array(await (await SELF.fetch(x.url!)).arrayBuffer())).keys()];
    expect(names.some((n) => n.includes("big"))).toBe(false);
    expect(names.some((n) => n.includes("recent"))).toBe(true);
  });

  it("sorts a folder's files for people, lists them a page at a time, and finds duplicates", async () => {
    const t = await signIn("space-list@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "Notes");
    const pic = "p".repeat(5000), dup = "d".repeat(3000);
    const c1 = await commit(t, { "a.md": "doc", "plan.xml": "<doc/>", "t.sqlite": "table", ".assets": { "p.png": pic, "1-map.png": dup, "f.zip": "zip" }, "board-map.png": dup, ".quiet": { "meta": { "x": { "1.json": "{\"v\":0}" } }, "format.json": "{}" } }, null);
    await move(t, lib, null, c1);
    const c2 = await commit(t, { "a.md": "doc, edited", "plan.xml": "<doc/>", "t.sqlite": "table 2", ".assets": { "1-map.png": dup, "f.zip": "zip" }, "board-map.png": dup, ".quiet": { "meta": { "x": { "1.json": "{\"a\":1}" } }, "format.json": "{}" } }, c1);
    await move(t, lib, c1, c2);
    await eventually(async () => (await fv(lib, "SELECT COUNT(*) AS n FROM file_versions"))[0].n, (n) => n >= 14);
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);

    const l = ((await (await call(t, "GET", "/v1/me/space")).json()) as any).libraries[0];
    expect(l.types.documents).toEqual({ bytes: "doc, edited".length + "<doc/>".length, files: 2 });
    expect(l.types.pictures).toEqual({ bytes: dup.length * 2, files: 2 });
    expect(l.types.tables).toEqual({ bytes: "table 2".length, files: 1 });
    expect(l.types.files).toEqual({ bytes: 3, files: 1 });
    expect(l.types.internal.files).toBe(2);
    expect(l.history_deleted).toEqual({ bytes: pic.length, files: 1 });
    expect(l.history_internal).toEqual({ bytes: 7, files: 1 });
    expect(l.duplicates).toEqual({ groups: 1, files: 2, bytes: dup.length });
    // Nothing is older than a week yet.
    expect(l.history_age).toEqual({ d7: 0, d30: 0, d90: 0 });

    const list = async (q: string) => (await (await call(t, "GET", `/v1/libraries/${lib}/space/files?${q}`)).json()) as any;
    let f = await list("view=files&limit=2");
    expect(f.total).toBe(6);
    expect(f.items.map((i: any) => i.path)).toEqual([".assets/1-map.png", "board-map.png"]);
    expect(f.items[0]).toMatchObject({ size: dup.length, copies: 2, deleted: false });
    expect((await list("view=files&offset=5&limit=2")).items).toHaveLength(1);
    f = await list("view=files&type=pictures&sort=name");
    expect(f.items.map((i: any) => i.path)).toEqual([".assets/1-map.png", "board-map.png"]);
    f = await list("view=history");
    expect(f.items.map((i: any) => [i.path, i.deleted])).toEqual([[".assets/p.png", true], ["t.sqlite", false], ["a.md", false]]);
    expect(f.items[0]).toMatchObject({ size: pic.length, history_bytes: pic.length, versions: 1 });
    f = await list("view=duplicates");
    expect(f.items.map((i: any) => i.path)).toEqual([".assets/1-map.png", "board-map.png"]);
    expect(f.items[0].group).toBe(f.items[1].group);
    // Someone else can't list it.
    const other = await signIn("space-list-other@example.com");
    expect((await call(other, "GET", `/v1/libraries/${lib}/space/files`)).status).toBe(404);

    // By file: the deleted picture's history and a.md's old version go; t.sqlite's stays.
    await age(user, 11 * 60_000);
    let sp = (await (await call(t, "POST", `/v1/libraries/${lib}/history/clear`, { deleted: true, paths: ["a.md"] })).json()) as any;
    expect(sp.libraries[0].history_deleted).toEqual({ bytes: 0, files: 0 });
    expect((await list("view=history")).items.map((i: any) => i.path)).toEqual(["t.sqlite"]);
    await drain(user, gcDone);
    const sha = (x: string) => objectSha("blob", enc.encode(x));
    expect(await held(user, await sha(pic))).toHaveLength(0);
    expect(await held(user, await sha("doc"))).toHaveLength(0);
    expect(await held(user, await sha("table"))).toHaveLength(1);
    expect(await held(user, await sha("doc, edited"))).toHaveLength(1);
    // The commits stay: only those versions were passed over.
    expect(((await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json()) as any).commits).toHaveLength(2);
    // .quiet's own history, as one.
    sp = (await (await call(t, "POST", `/v1/libraries/${lib}/history/clear`, { internal: true })).json()) as any;
    expect(sp.libraries[0].history_internal).toEqual({ bytes: 0, files: 0 });
    await drain(user, gcDone);
    expect(await held(user, await sha("{\"v\":0}"))).toHaveLength(0);
    expect(await held(user, await sha("{}"))).toHaveLength(1);
    expect((await call(t, "POST", `/v1/libraries/${lib}/history/clear`, { paths: "a.md" })).status).toBe(400);
  });

  it("clears only the history older than a time", async () => {
    const t = await signIn("space-age@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "Notes");
    const c1 = await commit(t, { "a.md": "v1", "gone.md": "old file", "keep.md": "same" }, null);
    await move(t, lib, null, c1);
    const c2 = await commit(t, { "a.md": "v2", "keep.md": "same" }, c1);
    await move(t, lib, c1, c2);
    const c3 = await commit(t, { "a.md": "v3", "keep.md": "same" }, c2);
    await move(t, lib, c2, c3);
    await eventually(async () => (await fv(lib, "SELECT COUNT(*) AS n FROM file_versions"))[0].n, (n) => n >= 6);
    // c1 and c2 were 40 and 20 days ago.
    await inDO(libraryStub(lib), (o) => { o.sql.exec("UPDATE log SET at = ? WHERE seq = 1", Date.now() - 40 * DAY); o.sql.exec("UPDATE log SET at = ? WHERE seq = 2", Date.now() - 20 * DAY); });
    await fv(lib, "UPDATE file_versions SET time = ? WHERE seq = 1", Date.now() - 40 * DAY);
    await fv(lib, "UPDATE file_versions SET time = ? WHERE seq = 2", Date.now() - 20 * DAY);
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);
    const l = ((await (await call(t, "GET", "/v1/me/space")).json()) as any).libraries[0];
    // Older than 30 days: c1 alone, whose a.md "v1" and gone.md go.
    expect(l.history_age.d30).toBe("v1".length + "old file".length);
    expect(l.history_age.d7).toBe("v1".length + "old file".length + "v2".length);
    expect(l.history_age.d90).toBe(0);

    await age(user, 11 * 60_000);
    await call(t, "POST", `/v1/libraries/${lib}/history/clear`, { before: Date.now() - 30 * DAY });
    expect(((await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json()) as any).commits.map((c: any) => c.commit)).toEqual([c3, c2]);
    await drain(user, gcDone);
    const sha = (x: string) => objectSha("blob", enc.encode(x));
    expect(await held(user, await sha("v1"))).toHaveLength(0);
    expect(await held(user, await sha("old file"))).toHaveLength(0);
    expect(await held(user, await sha("v2"))).toHaveLength(1);
    // keep.md's only row came with c1: it stays (c2 still has it), the rest of c1's go.
    const left = (await fv(lib, "SELECT path, seq FROM file_versions ORDER BY path, seq")).map((r: any) => `${r.path}@${r.seq}`);
    expect(left).toEqual(["a.md@2", "a.md@3", "keep.md@1"]);
  });

  it("deletes a folder removed from the cloud for good, at once", async () => {
    const t = await signIn("purge-now@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "Old");
    await move(t, lib, null, await commit(t, { "big.bin": "b".repeat(4000) }, null));
    await eventually(async () => (await fv(lib, "SELECT COUNT(*) AS n FROM file_versions"))[0].n, (n) => n === 1);
    expect((await call(t, "POST", `/v1/libraries/${lib}/purge`)).status).toBe(404);
    await call(t, "DELETE", `/v1/libraries/${lib}`);
    let sp = (await (await call(t, "GET", "/v1/me/space")).json()) as any;
    expect(sp.deleted.map((l: any) => [l.id, l.current.bytes])).toEqual([[lib, 4000]]);
    await age(user, 11 * 60_000);
    // Its Durable Object emptied before its row goes (the drop under way): the space page still answers, the folder at nothing.
    await libraryStub(lib).purge(user);
    const r = await call(t, "GET", "/v1/me/space");
    expect(r.status).toBe(200);
    expect(((await r.json()) as any).deleted.map((l: any) => [l.id, l.current.bytes])).toEqual([[lib, 0]]);
    expect((await call(t, "POST", `/v1/libraries/${lib}/purge`)).status).toBe(200);
    await drain(user, noJob("drop"));
    await drain(user, gcDone);
    expect(await E.DB.prepare("SELECT COUNT(*) AS n FROM libraries WHERE id = ?").bind(lib).first()).toMatchObject({ n: 0 });
    expect(await held(user, await objectSha("blob", enc.encode("b".repeat(4000))))).toHaveLength(0);
    sp = (await (await call(t, "GET", "/v1/me/space")).json()) as any;
    expect(sp.deleted).toEqual([]);
    expect(sp.usage.current + sp.usage.history).toBe(0);
  });

  it("lets go of 未完成的上传 once a folder is deleted, or when asked, not while another folder is being encrypted", async () => {
    const t = await signIn("pending-go@example.com");
    const user = await userOf(t);
    const kept = await newLibrary(t, "Kept");
    const keep = "k".repeat(70 * 1024);
    await move(t, kept, null, await commit(t, { "keep.bin": keep }, null));
    // A first upload that never finished: its blobs went up, no commit came.
    const stuck = await newLibrary(t, "Stuck");
    const big = await put(t, "blob", enc.encode("u".repeat(90 * 1024)));
    const small = await put(t, "blob", enc.encode("a small one"));
    const usage = async () => ((await (await call(t, "GET", "/v1/me/space")).json()) as any).usage;
    // Counted apart once a collection has seen it (written before the run began).
    await age(user, 60_000);
    await drain(user, gcDone);
    expect((await usage()).pending).toBe(90 * 1024 + 11);
    // Deleted: what went up in the last 10 minutes may still be on its way into a commit, so a run comes back for it.
    await call(t, "DELETE", `/v1/libraries/${stuck}`);
    await drain(user, (j) => j.some((x) => x.name === "gc" && x.state.phase === "start" && x.due > Date.now()));
    expect(await held(user, big)).toHaveLength(1);
    await age(user, 11 * 60_000);
    await drain(user, gcDone);
    expect(await held(user, big)).toHaveLength(0);
    expect(await held(user, small)).toHaveLength(0);
    expect(await held(user, await objectSha("blob", enc.encode(keep)))).toHaveLength(1);
    expect((await usage()).pending).toBe(0);
    // Asked for on 云端空间.
    const again = await put(t, "blob", enc.encode("v".repeat(80 * 1024)));
    await age(user, 11 * 60_000);
    const r = await call(t, "POST", "/v1/me/space/pending/clear");
    expect(r.status).toBe(200);
    await drain(user, gcDone);
    expect(await held(user, again)).toHaveLength(0);
    // A folder being encrypted sends its encrypted copy up first: deleting another one leaves that alone.
    await E.DB.prepare("INSERT INTO library_keys (library_id, epoch, box, created_at) VALUES (?, 1, 'x', ?)").bind(kept, Date.now()).run();
    const other = await newLibrary(t, "Other");
    const copy = await put(t, "blob", enc.encode("c".repeat(80 * 1024)));
    await age(user, 11 * 60_000);
    await call(t, "DELETE", `/v1/libraries/${other}`);
    await age(user, 11 * 60_000);
    await drain(user, gcDone);
    expect(await held(user, copy)).toHaveLength(1);
  });
});

describe("export", () => {
  it("zips every library's files, optionally with history, for one download", async () => {
    const t = await signIn("export@example.com"), other = await signIn("export-other@example.com");
    const user = await userOf(t);
    const big = new Uint8Array(P.chunk_size + 1_500_000);
    for (let i = 0; i < big.length; i++) big[i] = (i * 31 + (i >> 9)) & 255;
    const l1 = await newLibrary(t, "Notes"), l2 = await newLibrary(t, "Notes"), l3 = await newLibrary(t, "Empty");
    const c1 = await commit(t, { "a.md": "hello", "sub": { "b.md": "bee", "deeper": { "c.txt": "" } }, "big.bin": big, "周报.md": "中文" }, null, Date.UTC(2026, 10, 1, 9, 30));
    await move(t, l1, null, c1);
    const c2 = await commit(t, { "a.md": "hello again", "sub": { "b.md": "bee", "deeper": { "c.txt": "" } }, "big.bin": big, "周报.md": "中文" }, c1, Date.UTC(2026, 10, 2, 10, 0, 5));
    await move(t, l1, c1, c2);
    await move(t, l2, null, await commit(t, { "other.md": "second library" }, null));
    void l3;

    let r = await call(t, "POST", "/v1/me/export", { history: false });
    expect(r.status).toBe(202);
    let x = await r.json() as Export;
    expect(x.status).toBe("running");
    // One at a time: asking again answers the running one.
    expect(((await (await call(t, "POST", "/v1/me/export", {})).json()) as Export).id).toBe(x.id);
    await drain(user, noJob("export"));
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    expect(x).toMatchObject({ status: "ready", files: 6 });
    expect(x.url).toMatch(new RegExp(`^http://localhost:8787/v1/exports/${x.id}/`));
    // Someone else can't see it or get a link to it.
    expect((await call(other, "GET", `/v1/me/export/${x.id}`)).status).toBe(404);
    expect(((await (await call(other, "GET", "/v1/me/export")).json()) as any).exports).toEqual([]);
    // Each status read makes a new link; only the newest works, once.
    const stale = x.url!;
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    expect((await SELF.fetch(stale)).status).toBe(404);
    expect((await SELF.fetch(x.url!.replace(/[^/]+$/, "qs_wrong"))).status).toBe(404);
    r = await SELF.fetch(x.url!);
    expect(r.status).toBe(200);
    expect(r.headers.get("Content-Type")).toBe("application/zip");
    expect(r.headers.get("Content-Disposition")).toMatch(/^attachment; filename="Quiet export \d{4}-\d\d-\d\d\.zip"$/);
    const zip = new Uint8Array(await r.arrayBuffer());
    expect(zip.length).toBe(x.bytes);
    const files = readZip(zip);
    const text = (n: string) => new TextDecoder().decode(files.get(n));
    expect([...files.keys()].sort()).toEqual(["Notes (2)/other.md", "Notes/a.md", "Notes/big.bin", "Notes/sub/b.md", "Notes/sub/deeper/c.txt", "Notes/周报.md"]);
    expect(text("Notes/a.md")).toBe("hello again");
    expect(text("Notes/周报.md")).toBe("中文");
    const got = files.get("Notes/big.bin")!;
    expect(got.length).toBe(big.length);
    expect(await objectSha("blob", got)).toBe(await objectSha("blob", big));
    // The link was good once; the export stays for its day, with a new link at each look (a reload).
    expect((await SELF.fetch(x.url!)).status).toBe(404);
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    expect(x.status).toBe("ready");
    r = await SELF.fetch(`${x.url!}?day=2026-12-05`);
    expect(r.headers.get("Content-Disposition")).toBe('attachment; filename="Quiet export 2026-12-05.zip"');
    expect((await r.arrayBuffer()).byteLength).toBe(x.bytes);
    expect(await r2Keys(`exports/${user}/`)).toHaveLength(1);

    // With history: every version, named by its time.
    x = await (await call(t, "POST", "/v1/me/export", { history: true })).json() as Export;
    await drain(user, noJob("export"));
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    const all = readZip(new Uint8Array(await (await SELF.fetch(x.url!)).arrayBuffer()));
    const hist = [...all.keys()].filter((k) => k.includes("(history)")).sort();
    expect(hist).toEqual([
      "Notes (2) (history)/other (2025-11-24 160000).md",
      "Notes (history)/a (2026-11-01 093000).md", "Notes (history)/a (2026-11-02 100005).md",
      "Notes (history)/big (2026-11-01 093000).bin", "Notes (history)/sub/b (2026-11-01 093000).md",
      "Notes (history)/sub/deeper/c (2026-11-01 093000).txt", "Notes (history)/周报 (2026-11-01 093000).md",
    ]);
    expect(new TextDecoder().decode(all.get("Notes (history)/a (2026-11-01 093000).md"))).toBe("hello");

    // The other account's export has none of it.
    let y = await (await call(other, "POST", "/v1/me/export", {})).json() as Export;
    await drain(await userOf(other), noJob("export"));
    y = await (await call(other, "GET", `/v1/me/export/${y.id}`)).json() as Export;
    expect(y).toMatchObject({ status: "ready", files: 0 });
    expect(readZip(new Uint8Array(await (await SELF.fetch(y.url!)).arrayBuffer())).size).toBe(0);
  });

  it("expires an unused export after 24 hours", async () => {
    const t = await signIn("export-expiry@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t);
    await move(t, lib, null, await commit(t, { "a.md": "a" }, null));
    let x = await (await call(t, "POST", "/v1/me/export", {})).json() as Export;
    await drain(user, noJob("export"));
    expect(await r2Keys(`exports/${user}/`)).toHaveLength(1);
    await E.DB.prepare("UPDATE exports SET expires_at = ? WHERE id = ?").bind(Date.now() - 1, x.id).run();
    await cron();
    expect(await r2Keys(`exports/${user}/`)).toHaveLength(0);
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    expect(x).toMatchObject({ status: "expired", url: null });
  });

  it("writes the files' times in the client's local time", async () => {
    const t = await signIn("export-tz@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "Notes");
    const c1 = await commit(t, { "a.md": "one" }, null, Date.UTC(2026, 10, 1, 9, 30));
    await move(t, lib, null, c1);
    await move(t, lib, c1, await commit(t, { "a.md": "two" }, c1, Date.UTC(2026, 10, 2, 20, 0, 6)));
    // UTC+8: the second version was made at 04:00:06 on the 3rd there.
    let x = await (await call(t, "POST", "/v1/me/export", { history: true, tz_offset: 480 })).json() as Export;
    await drain(user, noJob("export"));
    x = await (await call(t, "GET", `/v1/me/export/${x.id}`)).json() as Export;
    const zip = new Uint8Array(await (await SELF.fetch(x.url!)).arrayBuffer());
    expect([...readZip(zip).keys()].sort()).toEqual(["Notes (history)/a (2026-11-01 173000).md", "Notes (history)/a (2026-11-03 040006).md", "Notes/a.md"]);
    expect(zipTimes(zip).get("Notes/a.md")).toBe("2026-11-03 04:00:06");
    expect(zipTimes(zip).get("Notes (history)/a (2026-11-01 173000).md")).toBe("2026-11-01 17:30:00");
  });

  it("falls back to the request's time zone, then UTC", () => {
    const t = Date.UTC(2026, 6, 1, 12, 0, 0), w = (z: Zone) => new Date(wallClock(t, z)).toISOString().slice(0, 19);
    expect(zoneOf(-300, "Asia/Tokyo")).toEqual({ offset: -300 });
    expect(zoneOf(undefined, "Asia/Tokyo")).toEqual({ zone: "Asia/Tokyo" });
    expect(zoneOf(10_000, "Not/A_Zone")).toBeNull();
    expect(zoneOf("480", undefined)).toBeNull();
    expect(w(zoneOf(undefined, "Asia/Tokyo"))).toBe("2026-07-01T21:00:00");
    // A zone follows its summer time; an offset doesn't.
    expect(w(zoneOf(undefined, "America/New_York"))).toBe("2026-07-01T08:00:00");
    expect(new Date(wallClock(Date.UTC(2026, 0, 1, 12), { zone: "America/New_York" })).toISOString().slice(11, 19)).toBe("07:00:00");
    expect(w(zoneOf(-300, null))).toBe("2026-07-01T07:00:00");
    expect(w(null)).toBe("2026-07-01T12:00:00");
  });
});

/** Each entry's MS-DOS time in the central directory, as `YYYY-MM-DD hh:mm:ss`. */
function zipTimes(b: Uint8Array): Map<string, string> {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength), out = new Map<string, string>(), two = (n: number) => String(n).padStart(2, "0");
  let e = b.length - 22;
  while (v.getUint32(e, true) !== 0x06054b50) e--;
  let p = v.getUint32(e + 16, true);
  for (let i = v.getUint16(e + 10, true); i > 0; i--) {
    const t = v.getUint16(p + 12, true), d = v.getUint16(p + 14, true), nl = v.getUint16(p + 28, true);
    const name = new TextDecoder().decode(b.subarray(p + 46, p + 46 + nl));
    out.set(name, `${(d >> 9) + 1980}-${two((d >> 5) & 15)}-${two(d & 31)} ${two(t >> 11)}:${two((t >> 5) & 63)}:${two((t & 31) * 2)}`);
    p += 46 + nl + v.getUint16(p + 30, true) + v.getUint16(p + 32, true);
  }
  return out;
}

describe("deleting the account", () => {
  it("ends every session at once, then removes everything of it and nothing of anyone else", async () => {
    const t = await signIn("leaving@example.com"), t2 = await signIn("leaving@example.com"), stay = await signIn("staying@example.com");
    const user = await userOf(t), other = await userOf(stay);
    const lib = await newLibrary(t);
    const c1 = await commit(t, { "a.md": "mine", "d": { "b.md": "also mine" } }, null);
    await move(t, lib, null, c1);
    const deleted = await newLibrary(t, "Deleted one");
    await move(t, deleted, null, await commit(t, { "z.md": "z" }, null));
    await call(t, "DELETE", `/v1/libraries/${deleted}`);
    const x = await (await call(t, "POST", "/v1/me/export", {})).json() as Export;
    await drain(user, noJob("export"));
    const keep = await newLibrary(stay);
    const k1 = await commit(stay, { "a.md": "mine" }, null);
    await move(stay, keep, null, k1);

    expect((await call(t, "DELETE", "/v1/me", { confirm: "someone@else.com" })).status).toBe(400);
    expect((await call(stay, "DELETE", "/v1/me", { confirm: "leaving@example.com" })).status).toBe(400);
    expect((await call(t, "DELETE", "/v1/me", { confirm: " Leaving@Example.com " })).status).toBe(202);
    expect((await call(t, "GET", "/v1/me")).status).toBe(401);
    expect((await call(t2, "GET", `/v1/libraries/${lib}/head`)).status).toBe(401);
    expect((await call(null, "POST", "/v1/auth/google", { id_token: "dev:leaving@example.com", device_id: "x", device_name: "x", platform: "macos" })).status).toBe(403);

    await drain(user, (jobs) => jobs.length === 0);
    expect(await r2Keys(`u/${user}/`)).toEqual([]);
    expect(await r2Keys(`exports/${user}/`)).toEqual([]);
    for (const [sql, ...args] of [
      ["SELECT COUNT(*) AS n FROM users WHERE id = ?", user], ["SELECT COUNT(*) AS n FROM identities WHERE user_id = ?", user],
      ["SELECT COUNT(*) AS n FROM sessions WHERE user_id = ?", user], ["SELECT COUNT(*) AS n FROM libraries WHERE user_id = ?", user],
      ["SELECT COUNT(*) AS n FROM exports WHERE user_id = ?", user],
    ] as [string, ...string[]][]) expect(await E.DB.prepare(sql).bind(...args).first(), sql).toMatchObject({ n: 0 });
    expect((await E.DB.prepare("SELECT kind FROM audit WHERE user_id = ?").bind(user).all()).results).toEqual([{ kind: "account_deleted" }]);
    for (const l of [lib, deleted]) for (const table of ["log", "file_versions"]) expect(await rows(libraryStub(l), table)).toBe(0);
    expect(await rows(accountStub(user), "objects")).toBe(0);
    expect(await rows(accountStub(user), "meta")).toBe(0);
    expect(await accountStub(user).jobs()).toEqual([]);
    expect(x.id).toBeTruthy();

    // The other account is untouched, the same contents included.
    expect(((await (await call(stay, "GET", `/v1/libraries/${keep}/head`)).json()) as any).commit).toBe(k1);
    expect((await call(stay, "GET", `/v1/objects/${await objectSha("blob", enc.encode("mine"))}`)).status).toBe(200);
    expect(await inDO(accountStub(other), (a) => a.sql.exec("SELECT COUNT(*) AS n FROM objects WHERE kind = 'blob'").one().n)).toBeGreaterThan(0);
    // Once it's done, the same Google account starts afresh.
    const again = await signIn("leaving@example.com");
    expect(await userOf(again)).not.toBe(user);
    expect(((await (await call(again, "GET", "/v1/libraries")).json()) as any).libraries).toEqual([]);
  });

  it("is nudged again by the Cron if it hasn't finished", async () => {
    const t = await signIn("stuck@example.com");
    const user = await userOf(t);
    await newLibrary(t);
    // Marked an hour ago, as if its alarm had been lost.
    await E.DB.prepare("UPDATE users SET deleted_at = ? WHERE id = ?").bind(Date.now() - 3_600_000, user).run();
    await cron();
    await drain(user, (jobs) => jobs.length === 0);
    expect(await E.DB.prepare("SELECT COUNT(*) AS n FROM users WHERE id = ?").bind(user).first()).toMatchObject({ n: 0 });
  });
});
