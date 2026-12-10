#!/usr/bin/env python3
"""Writes assets/releases/<version>.md, the notes 设置 › 更新日志 shows (compiled in), from a
release's dist/notes-<version>.md: its 中文 and English halves, with the release date (today
unless given) and the library layout this version writes (store::FORMAT, read from the source).
Run on the release branch before building the packages, then commit the file there and on main.

usage: scripts/release-notes.py <version> [dist/notes-<version>.md] [--date yyyy-mm-dd]
"""
import datetime, pathlib, re, sys

root = pathlib.Path(__file__).resolve().parent.parent
args = [a for a in sys.argv[1:] if not a.startswith('--')]
if not args: sys.exit(__doc__)
version = args[0]
notes = pathlib.Path(args[1]) if len(args) > 1 else root / 'dist' / f'notes-{version}.md'
date = sys.argv[sys.argv.index('--date') + 1] if '--date' in sys.argv else datetime.date.today().isoformat()
text = notes.read_text()
half = lambda head: re.search(rf'^## {head}\n(.*?)(?=^## |\Z)', text, re.S | re.M)
zh, en = half('中文'), half('English')
if not zh or not en: sys.exit(f'{notes}: needs a "## 中文" and an "## English" section')
fmt = re.search(r'pub const FORMAT: u32 = (\d+);', (root / 'crates/core/src/store.rs').read_text()).group(1)
out = root / 'assets' / 'releases' / f'{version}.md'
out.write_text(f'---\nversion: {version}\ndate: {date}\nformat: {fmt}\n---\n\n## 中文\n\n{zh.group(1).strip()}\n\n## English\n\n{en.group(1).strip()}\n')
print(f'{out.relative_to(root)}: {len(re.findall(r"^- ", zh.group(1), re.M))} points, format {fmt}, {date}')
