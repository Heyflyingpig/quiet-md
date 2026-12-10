//! Obsidian Bases (`.base`, #498): a query over a vault's notes by their properties, shown as
//! table or card views. Quiet's 文件夹表 (`folder`) is the same idea over one folder, so a base
//! reads as the folder table of the folder it picks (`file.inFolder("X")` / `file.folder == "X"`,
//! or the base's own folder), its views as the base has them:
//! - `table` and `cards` views → 表格视图 (Quiet has no card view of a folder);
//! - `order` → the columns in that order, the rest hidden; `sort` → 排序; `groupBy` → 分组;
//! - `filters` (`and` / `or`, global and the view's) → 筛选: `==`, `!=`, `>`, `>=`, `<`, `<=`,
//!   `.contains(…)`, `.isEmpty()` (and `!…`), `file.hasTag(…)` on a property or the title.
//!
//! What doesn't map (formulas, `limit`, nested groups of the other kind, functions on dates…) is
//! left out and listed in `BaseFile::skipped`, never guessed at. `file.name` is the 标题 column; a
//! `note.` prefix is the property itself. A base is read, never written.

use super::*;
use super::folder::Folder;
use crate::vfs::PathExt as _;
use std::path::{Path, PathBuf};

/// A YAML value as `.base` files use it: block maps and lists, flow lists, quoted or plain scalars.
#[derive(Clone, Debug, PartialEq)]
pub enum Yaml { Str(String), List(Vec<Yaml>), Map(Vec<(String, Yaml)>) }

impl Yaml {
    pub fn get(&self, key: &str) -> Option<&Yaml> { match self { Yaml::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v), _ => None } }
    pub fn str(&self) -> Option<&str> { match self { Yaml::Str(s) => Some(s), _ => None } }
    fn list(&self) -> &[Yaml] { match self { Yaml::List(l) => l, _ => &[] } }
}

/// What a base says, read: the folder it picks (as written, from the vault's top) and its views.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BaseFile {
    pub folder: Option<String>,
    pub views: Vec<BaseView>,
    /// What wasn't taken over, as written (a condition, `limit: 10`, a formula).
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BaseView {
    pub name: String,
    /// `cards` (shown as a table here).
    pub cards: bool,
    /// Columns in order, by property (`file.name` is the title).
    pub order: Vec<String>,
    pub sort: Vec<(String, bool)>,
    pub group: Option<(String, bool)>,
    /// The conditions, joined by 且 (`all`) or 或.
    pub all: bool,
    pub conds: Vec<(String, FilterOp, String)>,
}

/// Reads a `.base` file.
pub fn read(src: &str) -> BaseFile {
    let y = parse_yaml(src);
    let mut out = BaseFile::default();
    let mut global = (true, vec![]);
    if let Some(f) = y.get("filters") { filters(f, &mut out, &mut global, true) }
    if y.get("formulas").is_some() { out.skipped.push("formulas".into()) }
    for v in y.get("views").map_or(&[][..], Yaml::list) {
        let kind = v.get("type").and_then(Yaml::str).unwrap_or("table");
        if kind != "table" && kind != "cards" { out.skipped.push(format!("type: {kind}")); continue }
        let mut view = BaseView { name: v.get("name").and_then(Yaml::str).unwrap_or(if kind == "cards" { "Cards" } else { "Table" }).to_string(), cards: kind == "cards", all: true, ..Default::default() };
        let mut own = (true, vec![]);
        if let Some(f) = v.get("filters") { filters(f, &mut out, &mut own, true) }
        // the base's conditions and the view's hold together: one 且 list, or whichever has any
        (view.all, view.conds) = match (global.1.is_empty(), own.1.is_empty()) {
            (true, _) => own,
            (_, true) => global.clone(),
            _ if global.0 && own.0 => (true, global.1.iter().cloned().chain(own.1).collect()),
            _ => { out.skipped.push(format!("{}: filters", view.name)); global.clone() }
        };
        view.order = v.get("order").map_or(&[][..], Yaml::list).iter().filter_map(Yaml::str).map(prop).collect();
        for s in v.get("sort").map_or(&[][..], Yaml::list) {
            if let Some(p) = s.get("property").and_then(Yaml::str) { view.sort.push((prop(p), desc(s))) }
        }
        if let Some(g) = v.get("groupBy") && let Some(p) = g.get("property").and_then(Yaml::str) { view.group = Some((prop(p), desc(g))) }
        if let Some(l) = v.get("limit").and_then(Yaml::str) { out.skipped.push(format!("limit: {l}")) }
        out.views.push(view);
    }
    out
}

fn desc(y: &Yaml) -> bool { y.get("direction").and_then(Yaml::str).is_some_and(|d| d.eq_ignore_ascii_case("desc")) }

/// A property as a base names it: `note.x` is `x`, `file.name` the title.
fn prop(p: &str) -> String {
    let p = p.trim();
    match p { "file.name" | "file.basename" => TITLE.into(), _ => p.strip_prefix("note.").unwrap_or(p).to_string() }
}

/// The 标题 column, as `BaseView` names it.
pub const TITLE: &str = "\u{0}title";

/// A filter: a condition (a string), or `and` / `or` / `not` of more. `top`: not inside another
/// group, where a folder may be picked.
fn filters(y: &Yaml, out: &mut BaseFile, into: &mut (bool, Vec<(String, FilterOp, String)>), top: bool) {
    match y {
        Yaml::Str(s) => match cond(s) {
            Some(Cond_::Folder(f)) if top && into.0 && out.folder.is_none() => out.folder = Some(f),
            Some(Cond_::Is(c)) => into.1.push(c),
            _ => out.skipped.push(s.clone()),
        },
        Yaml::Map(m) => for (k, v) in m {
            let items = v.list();
            match k.as_str() {
                "and" | "or" => {
                    let all = k == "and";
                    // a group of the same kind as where it is, or the first one, joins it
                    if into.1.is_empty() && (top || into.0 == all) { into.0 = all }
                    if into.0 == all { for i in items { filters(i, out, into, top && all) } } else { out.skipped.push(format!("{k}: …")) }
                }
                "not" if items.len() == 1 && let Some(Cond_::Is((p, op, v))) = items[0].str().and_then(cond) && let Some(op) = negate(op) => into.1.push((p, op, v)),
                _ => out.skipped.push(format!("{k}: …")),
            }
        },
        Yaml::List(l) => for i in l { filters(i, out, into, top) },
    }
}

fn negate(op: FilterOp) -> Option<FilterOp> {
    use FilterOp::*;
    Some(match op { Is => IsNot, IsNot => Is, Contains => NotContains, NotContains => Contains, Empty => NotEmpty, NotEmpty => Empty, Gt => Le, Le => Gt, Lt => Ge, Ge => Lt, _ => return None })
}

enum Cond_ { Folder(String), Is((String, FilterOp, String)) }

/// One condition of a base, as Quiet can say it.
fn cond(s: &str) -> Option<Cond_> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('!') { Some(r) => (true, r.trim()), None => (false, s) };
    let lit = |v: &str| -> Option<String> {
        let v = v.trim();
        if let Some(q) = v.strip_prefix('"').and_then(|r| r.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|r| r.strip_suffix('\''))) { return Some(q.replace("\\\"", "\"")) }
        (v.parse::<f64>().is_ok() || v == "true" || v == "false").then(|| v.to_string())
    };
    let ident = |p: &str| { let p = p.trim(); (!p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))).then(|| prop(p)) };
    // a call: `x.f(args)`
    if let Some(open) = s.find('(') && s.ends_with(')') {
        let (head, args) = (&s[..open], &s[open + 1..s.len() - 1]);
        let one = lit(args);
        let (target, f) = head.rsplit_once('.')?;
        let made = match (target, f) {
            ("file", "inFolder") if !neg => return Some(Cond_::Folder(one?)),
            ("file", "hasTag") if !args.contains(',') => ("tags".to_string(), FilterOp::Contains, one?.trim_start_matches('#').to_string()),
            (p, "contains") => (ident(p)?, FilterOp::Contains, one?),
            (p, "isEmpty") if args.trim().is_empty() => (ident(p)?, FilterOp::Empty, String::new()),
            _ => return None,
        };
        return Some(Cond_::Is(if neg { let (p, op, v) = made; (p, negate(op)?, v) } else { made }));
    }
    if neg { return None }
    for (sym, op) in [("==", FilterOp::Is), ("!=", FilterOp::IsNot), (">=", FilterOp::Ge), ("<=", FilterOp::Le), (">", FilterOp::Gt), ("<", FilterOp::Lt)] {
        if let Some((l, r)) = s.split_once(sym) {
            if l.trim() == "file.folder" && op == FilterOp::Is { return Some(Cond_::Folder(lit(r)?)) }
            return Some(Cond_::Is((ident(l)?, op, lit(r)?)));
        }
    }
    None
}

/// Puts `b`'s views on folder table `f` of `base` (as `folder::load` read it), each condition, sort
/// and column on the column of its property; what names no column is left out (into `skipped`).
pub fn apply(b: &BaseFile, base: &mut Base, f: &Folder, skipped: &mut Vec<String>) {
    let Some(ti) = base.tables.iter().position(|t| t.id == f.table) else { return };
    let col = |t: &Table, p: &str| -> Option<FieldId> { if p == TITLE { Some(f.title) } else { t.fields.iter().skip(1).find(|x| x.name == p).map(|x| x.id) } };
    let mut views = vec![];
    for v in &b.views {
        let t = &base.tables[ti];
        let mut opts = ViewOpts::default();
        let mut miss = |p: &str| skipped.push(format!("{}: {}", v.name, if p == TITLE { "file.name" } else { p }));
        if !v.order.is_empty() {
            opts.order = v.order.iter().filter_map(|p| col(t, p).or_else(|| { miss(p); None })).collect();
            opts.hidden = t.fields.iter().map(|x| x.id).filter(|id| !opts.order.contains(id) && *id != f.title).collect();
        }
        for (p, d) in &v.sort { if let Some(id) = col(t, p) { opts.sorts.push(SortBy { field: id, desc: *d }) } else { miss(p) } }
        if let Some((p, d)) = &v.group { if let Some(id) = col(t, p) { opts.groups.push(SortBy { field: id, desc: *d }) } else { miss(p) } }
        opts.filter.all = v.all;
        for (p, op, val) in &v.conds {
            match col(t, p).and_then(|id| t.field(id)).filter(|x| query::ops_for(x.ty).contains(op)) {
                Some(x) => opts.filter.conds.push(Cond { field: x.id, op: *op, value: val.clone(), date: DateRef::Exact }),
                None => miss(p),
            }
        }
        views.push((v.name.clone(), opts));
    }
    if views.is_empty() { return }
    let taken: std::collections::HashSet<u64> = base.tables[ti].views.iter().map(|v| v.id).collect();
    let made: Vec<View> = views.into_iter().map(|(name, opts)| View { id: base.ids.fresh_unless(|x| taken.contains(&x)), name, kind: ViewKind::Grid, opts }).collect();
    base.tables[ti].views = made;
}

/// The folder a base picks, as a path from the vault's top (`/`-separated, no leading `/`).
pub fn folder_of(b: &BaseFile) -> Option<&str> { b.folder.as_deref().map(|f| f.trim_matches('/')) }

/// `.base`, in any case: an Obsidian Base.
pub fn is_base_name(name: &str) -> bool { name.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && e.eq_ignore_ascii_case("base")) }

/// The vault a base at `path` is in: the nearest folder above it holding `.obsidian`, else its own folder.
pub fn vault_of(path: &Path) -> PathBuf {
    let own = path.parent().unwrap_or(Path::new("")).to_path_buf();
    own.ancestors().find(|d| d.join(".obsidian").fs_is_dir()).map(Path::to_path_buf).unwrap_or(own)
}

/// What opening the base at `path` shows: the folder whose pages are its rows (`folder_of` from its
/// vault's top, else its own folder), its views as `folder::views_json` keeps a folder table's (the
/// columns by property, so the table reading the folder finds them), and what of it has no place
/// in them (`BaseFile::skipped` and what `apply` couldn't say), for the table to say so.
pub fn views_for(path: &Path) -> std::io::Result<(PathBuf, String, Vec<String>)> {
    let b = read(&crate::vfs::read_to_string(path)?);
    let own = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let dir = match folder_of(&b) { Some(f) if !f.is_empty() => vault_of(path).join(f), Some(_) => vault_of(path), None => own };
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (mut base, f) = folder::load(&dir, &name, None)?;
    let mut skipped = b.skipped.clone();
    apply(&b, &mut base, &f, &mut skipped);
    Ok((dir, folder::views_json(&base, f.table), skipped))
}

// ---------------------------------------------------------------- YAML, the part bases use

/// Reads `src` as the YAML a `.base` file holds: block maps (`key: value`, `key:` then a deeper
/// block), block lists (`- item`, `- key: value` starting a map), flow lists (`[a, "b"]`),
/// single- and double-quoted scalars, `|` / `>` blocks, comments. Anything else reads as text.
pub fn parse_yaml(src: &str) -> Yaml {
    let lines: Vec<(usize, String)> = src.lines().filter_map(|l| {
        let body = strip_comment(l);
        (!body.trim().is_empty()).then(|| (body.len() - body.trim_start().len(), body.trim_end().to_string()))
    }).collect();
    let mut i = 0;
    block(&lines, &mut i, 0)
}

/// `l` without a `#` comment (one outside quotes, after a space or at the start).
fn strip_comment(l: &str) -> &str {
    let (mut q, mut prev) = (None, ' ');
    for (i, c) in l.char_indices() {
        match (q, c) {
            (None, '"' | '\'') => q = Some(c),
            (Some(o), c) if c == o => q = None,
            (None, '#') if prev == ' ' || prev == '\t' => return &l[..i],
            _ => {}
        }
        prev = c;
    }
    l
}

/// The block at `lines[*i]`, indented at least `min`.
fn block(lines: &[(usize, String)], i: &mut usize, min: usize) -> Yaml {
    let Some((ind, first)) = lines.get(*i).cloned() else { return Yaml::Str(String::new()) };
    if ind < min { return Yaml::Str(String::new()) }
    let t = first.trim_start();
    if t == "-" || t.starts_with("- ") {
        let mut items = vec![];
        while let Some((n, l)) = lines.get(*i) && *n == ind && (l.trim_start() == "-" || l.trim_start().starts_with("- ")) {
            let rest = l.trim_start()[1..].trim_start().to_string();
            *i += 1;
            if rest.is_empty() { items.push(block(lines, i, ind + 1)); continue }
            if key_value(&rest).is_some() {
                // `- key: value`: a map whose keys line up with `key`
                let col = ind + (l.len() - l.trim_start().len() - ind) + 2 + (rest.len() - rest.trim_start().len());
                let mut sub = vec![(col, rest)];
                while let Some((n, l)) = lines.get(*i) && *n >= col { sub.push((*n, l.clone())); *i += 1 }
                let mut j = 0;
                items.push(block(&sub, &mut j, col));
            } else {
                items.push(scalar(&rest, lines, i, ind));
            }
        }
        return Yaml::List(items);
    }
    if key_value(t).is_some() {
        let mut map = vec![];
        while let Some((n, l)) = lines.get(*i) && *n == ind && let Some((k, v)) = key_value(l.trim_start()) {
            *i += 1;
            let value = if v.is_empty() {
                match lines.get(*i) {
                    // (a list may sit at the key's own indent)
                    Some((n, l)) if *n > ind || (*n == ind && l.trim_start().starts_with('-')) => block(lines, i, *n),
                    _ => Yaml::Str(String::new()),
                }
            } else { scalar(&v, lines, i, ind) };
            map.push((k, value));
        }
        return Yaml::Map(map);
    }
    *i += 1;
    scalar(t, lines, i, ind)
}

/// `key: value` (or `key:`): the key unquoted, and the rest.
fn key_value(t: &str) -> Option<(String, String)> {
    let (k, rest) = if let Some(q @ ('"' | '\'')) = t.chars().next() {
        let end = t[1..].find(q)? + 1;
        (t[1..end].to_string(), t[end + 1..].strip_prefix(':')?)
    } else {
        let at = t.find(": ").or_else(|| t.ends_with(':').then(|| t.len() - 1))?;
        let k = &t[..at];
        if k.is_empty() || k.contains(['{', '[', '"', '\'']) { return None }
        (k.trim().to_string(), &t[at + 1..])
    };
    Some((k, rest.trim().to_string()))
}

/// A value written after `key:` or `- `: a flow list, a quoted or plain scalar, or a `|` / `>`
/// block (the lines deeper than `ind` that follow).
fn scalar(v: &str, lines: &[(usize, String)], i: &mut usize, ind: usize) -> Yaml {
    let v = v.trim();
    if v.starts_with('|') || v.starts_with('>') {
        let mut text = vec![];
        while let Some((n, l)) = lines.get(*i) && *n > ind { text.push(l.trim().to_string()); *i += 1 }
        return Yaml::Str(text.join(if v.starts_with('|') { "\n" } else { " " }));
    }
    if let Some(inner) = v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return Yaml::List(split_flow(inner).into_iter().map(|s| Yaml::Str(unquote(&s))).collect());
    }
    Yaml::Str(unquote(v))
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') { return v[1..v.len() - 1].replace("''", "'") }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') { return v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\") }
    v.to_string()
}

/// `a, "b, c", d` → its items.
fn split_flow(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut q) = (vec![], String::new(), None);
    for c in s.chars() {
        match (q, c) {
            (None, '"' | '\'') => { q = Some(c); cur.push(c) }
            (Some(o), c) if c == o => { q = None; cur.push(c) }
            (None, ',') => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() { out.push(cur) }
    out.into_iter().map(|s| s.trim().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOKS: &str = r#"filters:
  and:
    - file.inFolder("Reading/Books")
    - file.hasTag("book")
formulas:
  ppu: "price / pages"
properties:
  author:
    displayName: Author
views:
  - type: table
    name: Reading now
    filters:
      and:
        - 'status == "reading"'
        - note.rating >= 4
        - '!summary.isEmpty()'
    order:
      - file.name
      - author
      - note.rating
      - formula.ppu
    sort:
      - property: rating
        direction: DESC
    groupBy:
      property: status
      direction: ASC
    limit: 10
  - type: cards
    name: "All, as cards" # a comment
    order: [file.name, status]
  - type: map
    name: Where
"#;

    #[test]
    fn a_base_reads_its_folder_views_and_conditions() {
        let b = read(BOOKS);
        assert_eq!(folder_of(&b), Some("Reading/Books"));
        assert_eq!(b.views.len(), 2);
        let v = &b.views[0];
        assert_eq!((v.name.as_str(), v.cards, v.all), ("Reading now", false, true));
        assert_eq!(v.order, [TITLE, "author", "rating", "formula.ppu"]);
        assert_eq!((v.sort.clone(), v.group.clone()), (vec![("rating".to_string(), true)], Some(("status".to_string(), false))));
        assert_eq!(v.conds, [("tags".to_string(), FilterOp::Contains, "book".to_string()), ("status".into(), FilterOp::Is, "reading".into()),
            ("rating".into(), FilterOp::Ge, "4".into()), ("summary".into(), FilterOp::NotEmpty, String::new())]);
        let c = &b.views[1];
        assert_eq!((c.name.as_str(), c.cards, c.order.clone()), ("All, as cards", true, vec![TITLE.to_string(), "status".into()]));
        assert_eq!(c.conds, [("tags".to_string(), FilterOp::Contains, "book".to_string())], "the base's own conditions hold in every view");
        assert_eq!(b.skipped, ["formulas", "limit: 10", "type: map"]);
    }

    #[test]
    fn conditions_quiet_cannot_say_are_left_out_not_guessed() {
        let b = read("filters:\n  or:\n    - 'status == \"done\"'\n    - file.mtime > now() - \"1 week\"\n    - and:\n        - a == 1\nviews:\n  - type: table\n    name: T\n");
        assert_eq!((b.views[0].all, b.views[0].conds.clone()), (false, vec![("status".to_string(), FilterOp::Is, "done".to_string())]));
        assert_eq!(b.skipped, ["file.mtime > now() - \"1 week\"", "and: …"]);
        // `file.folder ==` picks a folder too; `not` turns a condition round
        let b = read("filters:\n  and:\n    - file.folder == \"Notes\"\n    - not:\n        - tags.contains(\"x\")\nviews:\n  - type: table\n");
        assert_eq!((folder_of(&b), b.views[0].conds.clone()), (Some("Notes"), vec![("tags".to_string(), FilterOp::NotContains, "x".to_string())]));
        assert_eq!(b.views[0].name, "Table");
    }

    #[test]
    fn a_base_s_views_go_on_its_folder_s_table() {
        let d = std::env::temp_dir().join(format!("quiet-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("三体.md"), "---\nauthor: 刘慈欣\nrating: 5\nstatus: reading\nsummary: 好\ntags:\n  - book\n---\n").unwrap();
        std::fs::write(d.join("球状闪电.md"), "---\nauthor: 刘慈欣\nrating: 3\nstatus: done\ntags:\n  - book\n---\n").unwrap();
        let (mut base, f) = folder::load(&d, "Books", None).unwrap();
        let mut skipped = vec![];
        apply(&read(BOOKS), &mut base, &f, &mut skipped);
        let t = &base.tables[0];
        let id = |n: &str| t.field_named(n).unwrap().id;
        assert_eq!(t.views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Reading now", "All, as cards"]);
        let v = &t.views[0].opts;
        assert_eq!(v.order, [f.title, id("author"), id("rating")]);
        assert!(v.hidden.contains(&id("status")) && v.hidden.contains(&id("tags")) && !v.hidden.contains(&f.title));
        assert_eq!((v.sorts.clone(), v.groups.clone()), (vec![SortBy { field: id("rating"), desc: true }], vec![SortBy { field: id("status"), desc: false }]));
        assert_eq!(v.filter.conds.len(), 4);
        assert_eq!(skipped, ["Reading now: formula.ppu"]);
        // the view shows what Obsidian's does: the one book being read, rated 4 or more
        let shown: Vec<&Record> = t.records.iter().filter(|r| query::passes(&base, t, r, &v.filter, 0)).collect();
        assert_eq!(shown.iter().map(|r| r.get(f.title).clone()).collect::<Vec<_>>(), [Value::Text("三体".into())]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Opening a base: its folder found from the vault's top, its views handed over the way a folder
    /// table keeps them, and read back on the folder they show what Obsidian does.
    #[test]
    fn a_base_opens_on_its_vault_s_folder() {
        let d = std::env::temp_dir().join(format!("quiet-base-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        std::fs::create_dir_all(d.join("Books")).unwrap();
        std::fs::create_dir_all(d.join("Bases")).unwrap();
        std::fs::write(d.join("Books/三体.md"), "---\nauthor: 刘慈欣\nrating: 5\nstatus: reading\ntags:\n  - book\n---\n").unwrap();
        std::fs::write(d.join("Books/球状闪电.md"), "---\nauthor: 刘慈欣\nrating: 3\nstatus: done\ntags:\n  - book\n---\n").unwrap();
        let base = d.join("Bases/书.base");
        std::fs::write(&base, BOOKS.replace("Reading/Books", "Books")).unwrap();
        assert!(is_base_name("书.base") && is_base_name("x.BASE") && !is_base_name(".base") && !is_base_name("base"));
        assert_eq!(vault_of(&base), d);
        let (dir, views, skipped) = views_for(&base).unwrap();
        assert_eq!(dir, d.join("Books"));
        // the formula, the limit, and the condition on a property no page has: listed, never guessed
        assert!(skipped.iter().any(|s| s.contains("formula.ppu")) && skipped.iter().any(|s| s.contains("summary")), "{skipped:?}");
        let (b, f) = folder::load(&d.join("Books"), "Books", Some(&views)).unwrap();
        let t = &b.tables[0];
        assert_eq!(t.views[0].name, "Reading now");
        let shown: Vec<&Record> = t.records.iter().filter(|r| query::passes(&b, t, r, &t.views[0].opts.filter, 0)).collect();
        assert_eq!(shown.iter().map(|r| r.get(f.title).clone()).collect::<Vec<_>>(), [Value::Text("三体".into())]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
