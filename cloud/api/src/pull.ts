// What changed from one commit to another, with the new commit, its new trees
// and the small contents along (docs/design/cloud-sync.md §6.3): the answer to
// `/changes`, and what the live feed sends with a head to a device that takes it.

import { encodeFramed, type Changes, type Head } from "../../shared/api";
import type { Kind } from "../../shared/objects";
import { INLINE_BLOB, type Account } from "./account";
import type { Env } from "./env";
import { blobKey } from "./jobs";

type AccountStub = DurableObjectStub<Account>;

export async function pull(env: Env, user: string, account: AccountStub, head: Head, from: string | null, to: string | null | undefined, budget: number, extra: object = {}): Promise<Uint8Array> {
  const target = to === undefined ? head.commit : to;
  const sealed = target !== null && from !== target ? await account.sealedCommit(target) : false;
  if (sealed) return pullSealed(env, user, account, head, from, target!, budget, extra);
  const got = from === target ? { changes: [], objects: [] } : await account.changes(from, target);
  const list = got.changes;
  // The new commit and its new trees first, then contents.
  const out: [string, Kind, Uint8Array][] = got.objects.map((o) => [o.sha, o.kind, new Uint8Array(o.bytes)]);
  if (list) {
    const want = new Map<string, number>();
    for (const c of list) if (c.sha && !c.chunks && c.size <= budget) want.set(c.sha, c.size);
    let size = 0, reads = 0;
    // Small blobs are in the account: no R2 read for them.
    const held = new Map((await account.getSmall([...want.keys()].filter((s) => want.get(s)! <= INLINE_BLOB))).map((o) => [o.sha, new Uint8Array(o.bytes)]));
    for (const [sha, n] of [...want].sort((a, b) => a[1] - b[1])) {
      if (size + n > budget) break;
      const h = held.get(sha);
      if (h) { size += h.length; out.push([sha, "blob", h]); continue; }
      if (++reads > 32) break;
      const o = await env.OBJECTS.get(blobKey(user, sha));
      if (!o) continue;
      const b = new Uint8Array(await o.arrayBuffer());
      size += b.length;
      out.push([sha, "blob", b]);
    }
  }
  const answer: Changes = { head, to: target, changes: list };
  return encodeFramed({ ...answer, ...extra }, out);
}

/**
 * `/changes` to an encrypted library's commit (cloud-e2ee.md §7): no files to name (`changes`
 * null, the device compares the trees), the commit and the trees and chunk lists it adds, then
 * its new blobs, smallest first, up to `budget` and as many R2 reads as a request may make.
 */
async function pullSealed(env: Env, user: string, account: AccountStub, head: Head, from: string | null, to: string, budget: number, extra: object): Promise<Uint8Array> {
  const got = await account.changesSealed(from, to);
  const out: [string, Kind, Uint8Array][] = got.objects.map((o) => [o.sha, o.kind, new Uint8Array(o.bytes)]);
  const held = new Map((await account.getSmall(got.blobs)).map((o) => [o.sha, new Uint8Array(o.bytes)]));
  let size = 0, reads = 0;
  const sized = await account.sizes(got.blobs);
  for (const sha of [...got.blobs].sort((a, b) => (sized[a] ?? 0) - (sized[b] ?? 0))) {
    const n = sized[sha] ?? 0;
    if (size + n > budget) break;
    const h = held.get(sha);
    if (h) { size += h.length; out.push([sha, "blob", h]); continue; }
    if (++reads > 32) break;
    const o = await env.OBJECTS.get(blobKey(user, sha));
    if (!o) continue;
    const b = new Uint8Array(await o.arrayBuffer());
    size += b.length;
    out.push([sha, "blob", b]);
  }
  const answer: Changes = { head, to, changes: null };
  return encodeFramed({ ...answer, ...extra }, out);
}
