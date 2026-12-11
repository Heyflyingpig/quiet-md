#!/usr/bin/env python3
"""Times 重启以更新 on macOS, from the click to the new version's first frame, in phases.

    python3 tools/perf/update_restart.py <work dir> [runs] [--pubkey-dir <dir>] [--library <template>] [--bump]

Needs a devtools build made with a throwaway update key (docs/UPDATES.md, Testing):

    minisign -G -W -p <dir>/test.pub -s <dir>/test.key
    QUIET_MD_UPDATE_PUBKEY="$(tail -1 <dir>/test.pub)" cargo build --release --features devtools --bin quiet_md

It wraps target/release/quiet_md in an ad-hoc signed Quiet.app (Info.plist and icon from a
skeleton bundle, /Applications/Quiet.app by default, only read), zips the same app as version
9.9.9, signs the zip with the test key and serves it on 127.0.0.1 as an update. Each run copies
the app into <work>/run-N/apps, starts it with its own library, HOME, cloud home, log folder and
update folder (nothing of the user's is read or written), and plays the devtools step `update`:
检查更新, wait for the package to be staged, then the 重启 button's path (`update::install`).
The old copy's window is parked as scripted windows are; the new one is opened with `open -g`
(no focus taken) and parked too (`update::relaunch_args`).

Phases, on the wall clock (ms):
  quit      the click to the old process's exit (save, quit handlers, the process going)
  swap      the exit to the new bundle being in place (the helper's wait and its two renames)
  launch    the swap to the new process's exec (LaunchServices; Gatekeeper's first look)
  start     the exec to the new window's first frame (the new version's own start-up)
  list      the first frame to the library's listing being in (0 when it came before)
  total     the click to the first frame
  content   the click to the listing being in

--library copies a library template (tools/perf/launch/fixtures.py) for each run. --bump drops
the old version's parse cache once it has quit, as a real new version (another
CARGO_PKG_VERSION) would find it unusable.
"""
import json, os, re, shutil, socket, subprocess, sys, threading, time, http.server, functools

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
VERSION = '9.9.9'
NAME = f'quiet-md-{VERSION}-macos-arm64.zip'


def now(): return time.time() * 1e3


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p


def make_app(out, binary, skeleton):
    shutil.rmtree(out, ignore_errors=True)
    subprocess.run(['ditto', skeleton, out], check=True)
    shutil.copy(binary, os.path.join(out, 'Contents/MacOS/quiet_md'))
    subprocess.run(['codesign', '--force', '--deep', '--sign', '-', out], check=True, stderr=subprocess.DEVNULL)
    subprocess.run(['xattr', '-cr', out], check=True)


def serve(root):
    port = free_port()
    handler = functools.partial(type('Quiet', (http.server.SimpleHTTPRequestHandler,), {'log_message': lambda *a: None}), directory=root)
    srv = http.server.ThreadingHTTPServer(('127.0.0.1', port), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, f'http://127.0.0.1:{port}'


def prepare(work, binary, skeleton, keydir):
    app = os.path.join(work, 'Quiet.app')
    make_app(app, binary, skeleton)
    srv = os.path.join(work, 'srv')
    shutil.rmtree(srv, ignore_errors=True)
    os.makedirs(os.path.join(srv, 'latest')); os.makedirs(os.path.join(srv, f'v{VERSION}'))
    z = os.path.join(srv, f'v{VERSION}', NAME)
    subprocess.run(['ditto', '-c', '-k', '--keepParent', app, z], check=True)
    subprocess.run(['minisign', '-S', '-s', os.path.join(keydir, 'test.key'), '-m', z, '-x', z + '.minisig', '-t', NAME], check=True, stdout=subprocess.DEVNULL)
    return app, srv, z


def run(n, work, app, srv_root, z, base, library=None, bump=False):
    d = os.path.join(work, f'run-{n}')
    shutil.rmtree(d, ignore_errors=True)
    for sub in ('apps', 'home', 'cloud', 'logs'): os.makedirs(os.path.join(d, sub))
    if library: subprocess.run(['cp', '-R', library, os.path.join(d, 'lib')], check=True)
    else: os.makedirs(os.path.join(d, 'lib'))
    os.makedirs(os.path.join(d, 'lib', '.quiet'), exist_ok=True)
    json.dump({'language': 'en', 'english': True}, open(os.path.join(d, 'lib', '.quiet', 'preferences.json'), 'w'))
    mine = os.path.join(d, 'apps', 'Quiet.app')
    subprocess.run(['ditto', app, mine], check=True)
    manifest = {'version': VERSION, 'url': f'{base}/v{VERSION}/{NAME}', 'size': os.path.getsize(z), 'signature': open(z + '.minisig').read()}
    json.dump(manifest, open(os.path.join(srv_root, 'latest', 'update-macos-arm64.json'), 'w'))
    script = os.path.join(d, 'script.txt')
    open(script, 'w').write('update\n')
    log1, log2 = os.path.join(d, 'log-old'), os.path.join(d, 'log-new')
    env = {'HOME': os.path.join(d, 'home'), 'QUIET_MD_HOME': os.path.join(d, 'lib'), 'QUIET_CLOUD_HOME': os.path.join(d, 'cloud'),
           'QUIET_MD_LOG_DIR': os.path.join(d, 'logs'), 'QUIET_MD_UPDATE_URL': f'{base}/latest', 'QUIET_NO_TELEMETRY': '1', 'DO_NOT_TRACK': '1',
           'FDL_SCRIPT': script, 'FDL_FRAMES': '1', 'FDL_RELAUNCH_LOG': log2, 'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'TMPDIR': os.environ.get('TMPDIR', '/tmp')}
    exe = os.path.join(mine, 'Contents/MacOS/quiet_md')
    ino = os.stat(exe).st_ino
    p = subprocess.Popen([exe], env=env, cwd=d, stdout=open(log1, 'w'), stderr=subprocess.STDOUT)
    t = {}
    end = now() + 120e3
    while now() < end:
        txt = open(log1).read()
        m = re.search(r'update-restart epoch-ms ([\d.]+)', txt)
        if m:
            t['click'] = float(m.group(1))
            # The new copy plays the same script: it only waits, then quits.
            open(script, 'w').write('wait 800\nquit\n')
            break
        if p.poll() is not None: break
        time.sleep(0.005)
    if 'click' not in t:
        p.kill(); raise SystemExit(f'run {n}: no restart (see {log1})')
    while now() < end and p.poll() is None: time.sleep(0.001)
    t['exit'] = now()
    # A new version reads every document again: what it parsed last launch was another version's.
    if bump: shutil.rmtree(os.path.join(d, 'home', 'Library', 'Caches', 'quiet-md', 'list'), ignore_errors=True)
    while now() < end:
        try:
            if os.stat(exe).st_ino != ino: t['swap'] = now(); break
        except FileNotFoundError: pass
        time.sleep(0.001)
    while now() < end:
        m = os.path.exists(log2) and re.search(r'first-frame epoch-ms ([\d.]+) draw [\d.]+ exec epoch-ms ([\d.]+)', open(log2).read())
        if m: t['frame'], t['exec'] = float(m.group(1)), float(m.group(2)); break
        time.sleep(0.005)
    while now() < end:
        m = os.path.exists(log2) and re.search(r'listed epoch-ms ([\d.]+)', open(log2).read())
        if m: t['loaded'] = max(float(m.group(1)), t['frame']); break
        if subprocess.run(['pgrep', '-f', exe], stdout=subprocess.DEVNULL).returncode != 0: break
        time.sleep(0.005)
    # The new copy quits by itself (its script); nothing of ours may stay.
    while now() < end and subprocess.run(['pgrep', '-f', exe], stdout=subprocess.DEVNULL).returncode == 0: time.sleep(0.1)
    if subprocess.run(['pgrep', '-f', exe], stdout=subprocess.DEVNULL).returncode == 0:
        subprocess.run(['pkill', '-f', exe]); print(f'run {n}: the new copy had to be stopped', file=sys.stderr)
    if 'frame' not in t: raise SystemExit(f'run {n}: the new version never drew (see {log2})')
    return {'quit': t['exit'] - t['click'], 'swap': t['swap'] - t['exit'], 'launch': t['exec'] - t['swap'],
            'start': t['frame'] - t['exec'], 'list': t.get('loaded', t['frame']) - t['frame'], 'total': t['frame'] - t['click'],
            'content': t.get('loaded', t['frame']) - t['click']}


def main():
    args = sys.argv[1:]
    keydir = None
    library = None
    if '--library' in args:
        i = args.index('--library'); library = os.path.abspath(args[i + 1]); del args[i:i + 2]
    bump = '--bump' in args
    if bump: args.remove('--bump')
    if '--pubkey-dir' in args:
        i = args.index('--pubkey-dir'); keydir = args[i + 1]; del args[i:i + 2]
    work = os.path.abspath(args[0]); runs = int(args[1]) if len(args) > 1 else 5
    keydir = keydir or os.path.join(work, 'key')
    os.makedirs(work, exist_ok=True)
    binary = os.environ.get('FDL_BIN') or os.path.join(REPO, 'target', 'release', 'quiet_md')
    skeleton = os.environ.get('QUIET_SKELETON', '/Applications/Quiet.app')
    app, srv_root, z = prepare(work, binary, skeleton, keydir)
    srv, base = serve(srv_root)
    rows = []
    for n in range(runs):
        r = run(n, work, app, srv_root, z, base, library, bump)
        rows.append(r)
        print(f'run {n}: ' + '  '.join(f'{k} {v:7.1f}' for k, v in r.items()), flush=True)
    srv.shutdown()
    med = lambda k: sorted(r[k] for r in rows)[len(rows) // 2]
    print('median: ' + '  '.join(f'{k} {med(k):7.1f}' for k in rows[0]))


if __name__ == '__main__':
    main()
