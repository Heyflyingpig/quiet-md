//! Block-level changes between two versions, for tinting one of them in place.
//!
//! The line diff in `diff.rs` answers "what text changed"; this answers "which
//! blocks do I paint". Rows are the document's text-bearing blocks in reading
//! order, compared with an LCS the same way, so an inserted paragraph shifts
//! nothing and a rewritten one is one changed block, not a delete plus an add.
//! Ids are per parse, so marks always belong to the *newer* document passed in:
//! the export is `(new.id, …)`.

use crate::model::{Block, BlockId, BlockKind, Document};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Only in the newer version.
    Added,
    /// Same kind and position, different text.
    Changed,
}

/// Beyond this many text blocks the table (O(n·m)) is not worth the pause.
const MAX_BLOCKS: usize = 2000;

struct Row {
    id: BlockId,
    /// Blocks of a different kind are never "the same block, edited".
    kind: u8,
    text: String,
}

fn kind_tag(k: &BlockKind) -> u8 {
    match k {
        BlockKind::Text => 0,
        BlockKind::Heading { .. } => 1,
        BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => 2,
        BlockKind::Code { .. } => 3,
        _ => 4,
    }
}

fn rows(blocks: &[Block], out: &mut Vec<Row>) {
    for b in blocks {
        let text = b.text.plain_text();
        // Containers carry no text of their own; their children do the work.
        if !text.trim().is_empty() {
            out.push(Row { id: b.id, kind: kind_tag(&b.kind), text });
        }
        rows(&b.children, out);
    }
}

pub fn block_changes(old: &Document, new: &Document) -> Vec<(BlockId, Change)> {
    let (mut a, mut b) = (vec![], vec![]);
    rows(&old.blocks, &mut a);
    rows(&new.blocks, &mut b);
    if a.is_empty() || b.is_empty() || a.len() > MAX_BLOCKS || b.len() > MAX_BLOCKS {
        return if a.is_empty() { b.iter().map(|r| (r.id, Change::Added)).collect() } else { vec![] };
    }
    steps(&a, &b).into_iter().filter_map(|s| match s {
        Step::Added(j) => Some((b[j].id, Change::Added)),
        Step::Changed(_, j) => Some((b[j].id, Change::Changed)),
        _ => None,
    }).collect()
}

/// One text block's fate between two versions (`block_diff`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Hunk {
    Added { kind: String, text: String },
    Removed { kind: String, text: String },
    Changed { kind: String, before: String, after: String },
}

/// What changed from `old` to `new`, block by block in reading order: blocks
/// with text, aligned as `block_changes` aligns them, with what they said.
/// Past `MAX_BLOCKS` either side, every block of each is listed as removed and added.
pub fn block_diff(old: &Document, new: &Document) -> Vec<Hunk> {
    let (mut a, mut b) = (vec![], vec![]);
    rows(&old.blocks, &mut a);
    rows(&new.blocks, &mut b);
    let name = |k: u8| ["text", "heading", "list", "code", "other"][k as usize].to_string();
    let all = if a.len() > MAX_BLOCKS || b.len() > MAX_BLOCKS { (0..a.len()).map(Step::Removed).chain((0..b.len()).map(Step::Added)).collect() } else { steps(&a, &b) };
    all.into_iter().filter_map(|s| match s {
        Step::Same => None,
        Step::Added(j) => Some(Hunk::Added { kind: name(b[j].kind), text: b[j].text.clone() }),
        Step::Removed(i) => Some(Hunk::Removed { kind: name(a[i].kind), text: a[i].text.clone() }),
        Step::Changed(i, j) => Some(Hunk::Changed { kind: name(b[j].kind), before: a[i].text.clone(), after: b[j].text.clone() }),
    }).collect()
}

enum Step { Same, Added(usize), Removed(usize), Changed(usize, usize) }

/// The LCS of `a` and `b` by kind and text; removed and added runs at the same
/// spot paired by kind, so a rewritten paragraph reads as changed rather than
/// as two unrelated blocks.
fn steps(a: &[Row], b: &[Row]) -> Vec<Step> {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    let mut dp = vec![0u32; (n + 1) * w];
    let same = |i: usize, j: usize| a[i].kind == b[j].kind && a[i].text == b[j].text;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * w + j] = if same(i, j) { dp[(i + 1) * w + j + 1] + 1 } else { dp[(i + 1) * w + j].max(dp[i * w + j + 1]) };
        }
    }
    let mut out = vec![];
    let (mut removed, mut added): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    let flush = |removed: &mut Vec<usize>, added: &mut Vec<usize>, out: &mut Vec<Step>| {
        // The k-th added with the k-th removed, when of the same kind.
        let mut paired = vec![false; removed.len()];
        for (k, &j) in added.iter().enumerate() {
            match removed.get(k) { Some(&i) if a[i].kind == b[j].kind => { paired[k] = true; out.push(Step::Changed(i, j)) } _ => out.push(Step::Added(j)) }
        }
        out.extend(removed.iter().zip(&paired).filter(|(_, p)| !**p).map(|(&i, _)| Step::Removed(i)));
        removed.clear();
        added.clear();
    };
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if same(i, j) { flush(&mut removed, &mut added, &mut out); out.push(Step::Same); i += 1; j += 1 }
        else if dp[(i + 1) * w + j] >= dp[i * w + j + 1] { removed.push(i); i += 1 }
        else { added.push(j); j += 1 }
    }
    removed.extend(i..n);
    added.extend(j..m);
    flush(&mut removed, &mut added, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Block, BlockKind, RichText};

    fn doc(paras: &[(&str, &str)]) -> Document {
        let mut d = Document::default();
        d.blocks = paras
            .iter()
            .map(|(text, kind)| {
                let k = match *kind {
                    "h" => BlockKind::Heading { level: 1, seq_auto: false },
                    "c" => BlockKind::Code { lang: String::new(), caption: None, wrap: false, show_code: false },
                    _ => BlockKind::Text,
                };
                Block::new(k, RichText::plain(text.to_string()))
            })
            .collect();
        d
    }

    #[test]
    fn identical_documents_change_nothing() {
        let a = doc(&[("one", "p"), ("two", "p")]);
        let b = doc(&[("one", "p"), ("two", "p")]);
        assert!(block_changes(&a, &b).is_empty());
    }

    #[test]
    fn inserted_paragraphs_are_added() {
        let a = doc(&[("one", "p"), ("three", "p")]);
        let b = doc(&[("one", "p"), ("two", "p"), ("three", "p")]);
        let out = block_changes(&a, &b);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1, Change::Added);
        assert_eq!(b.blocks[1].id, out[0].0);
    }

    #[test]
    fn rewritten_paragraphs_are_changed_not_replaced() {
        let a = doc(&[("one", "p"), ("two", "p")]);
        let b = doc(&[("one", "p"), ("TWO", "p")]);
        let out = block_changes(&a, &b);
        assert_eq!(out, vec![(b.blocks[1].id, Change::Changed)]);
    }

    #[test]
    fn a_different_kind_is_an_addition() {
        let a = doc(&[("one", "p")]);
        let b = doc(&[("one", "h")]);
        assert_eq!(block_changes(&a, &b), vec![(b.blocks[0].id, Change::Added)]);
    }

    #[test]
    fn nested_blocks_are_compared_too() {
        let mut a = doc(&[("", "p")]);
        a.blocks[0].children = vec![Block::new(BlockKind::Text, RichText::plain("inner"))];
        let mut b = doc(&[("", "p")]);
        b.blocks[0].children = vec![Block::new(BlockKind::Text, RichText::plain("INNER"))];
        let out = block_changes(&a, &b);
        assert_eq!(out, vec![(b.blocks[0].children[0].id, Change::Changed)]);
    }
}
