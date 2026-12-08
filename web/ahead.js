// A request the sync worker sends ahead of the engine (sync-worker.js's ahead), read in whole, or
// given up once `stall` ms pass without a byte (headers or body): a stalled request would hold
// the whole step up. Tested by ahead.test.mjs (node --test, run by scripts/check.py).
export async function fetchAll(url, init, stall) {
  const stop = new AbortController();
  let timer = setTimeout(() => stop.abort(), stall);
  const awake = () => { clearTimeout(timer); timer = setTimeout(() => stop.abort(), stall); };
  try {
    const r = await fetch(url, { ...init, signal: stop.signal });
    if (!r.ok) return null;
    const parts = [], read = r.body.getReader();
    let n = 0;
    for (let c; !(c = await read.read()).done; ) { awake(); parts.push(c.value); n += c.value.length; }
    const body = new Uint8Array(n);
    for (let o = 0, i = 0; i < parts.length; o += parts[i++].length) body.set(parts[i], o);
    return body;
  } finally { clearTimeout(timer); }
}
