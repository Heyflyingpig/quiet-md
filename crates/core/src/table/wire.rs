//! A base over the wire: the agent panel's 数据表 (integrations/codex/PANEL.md, "数据表"), whose
//! SQLite work the panel's server does on the real file. JSON of the tables as they are (a number
//! JSON can't hold goes as text); the id generator stays behind: the reader's own learns every id
//! in use.

use super::model::*;
use super::ops::Dirty;

#[derive(serde::Serialize)]
struct Out<'a> { base: &'a Base, dirty: &'a Dirty }
#[derive(serde::Deserialize)]
struct In { base: Base, #[serde(default)] dirty: Dirty }

/// `base` and what of it the file has yet to be told (`sqlite::save`'s `dirty`).
pub fn encode(base: &Base, dirty: &Dirty) -> Vec<u8> { serde_json::to_vec(&Out { base, dirty }).unwrap_or_default() }

/// What `encode` wrote; the base's ids know every id in it.
pub fn decode(bytes: &[u8]) -> anyhow::Result<(Base, Dirty)> {
    let In { mut base, dirty } = serde_json::from_slice(bytes).map_err(|e| anyhow::anyhow!("数据表 over the wire: {e}"))?;
    let mut ids = IdGen::default();
    ids.take(base.all_ids());
    ids.take(base.tables.iter().flat_map(|t| t.records.iter().map(|r| r.id)));
    base.ids = ids;
    Ok((base, dirty))
}

/// `Value::Number`: a finite number as a JSON number, NaN and the infinities as text.
pub(crate) mod number {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        if v.is_finite() { s.serialize_f64(*v) } else { s.serialize_str(if v.is_nan() { "NaN" } else if *v > 0. { "inf" } else { "-inf" }) }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum N { F(f64), S(String) }
        Ok(match N::deserialize(d)? { N::F(f) => f, N::S(s) => match s.as_str() { "inf" => f64::INFINITY, "-inf" => f64::NEG_INFINITY, _ => f64::NAN } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{Doc, field, sample};

    #[test]
    fn a_base_round_trips() {
        let mut doc = Doc::new(sample::demo(field::now()));
        doc.base.writer = Writer("agent:codex".into());
        let t = doc.base.tables[0].id;
        let r = doc.base.tables[0].records[0].id;
        doc.dirty.row(t, r);
        doc.dirty.schema.insert(t);
        doc.dirty.dropped.push("旧表".into());
        doc.dirty.meta = true;
        let (base, dirty) = decode(&encode(&doc.base, &doc.dirty)).unwrap();
        assert_eq!(base, doc.base);
        assert_eq!(dirty, doc.dirty);
        assert_eq!(base.writer.0, "agent:codex");
        // every record's every field as it was (PartialEq on Base skips nothing of the tables)
        for (a, b) in base.tables.iter().zip(&doc.base.tables) { assert_eq!(a.records, b.records); assert_eq!(a.views, b.views); assert_eq!(a.fields, b.fields); }
        // the reader's ids know those in use: a fresh one is none of them
        let mut base = base;
        let used: std::collections::HashSet<u64> = base.all_ids().collect();
        for _ in 0..100 { assert!(!used.contains(&base.new_id())); }
    }

    #[test]
    fn numbers_json_cant_hold() {
        let mut rec = Record { id: 7, ..Default::default() };
        rec.cells.insert(1, Value::Number(f64::INFINITY));
        rec.cells.insert(2, Value::Number(f64::NEG_INFINITY));
        rec.cells.insert(3, Value::Number(f64::NAN));
        rec.cells.insert(4, Value::Number(0.1 + 0.2));
        rec.cells.insert(5, Value::List(vec![Value::Text("a".into()), Value::Date(1_700_000_000_000), Value::Bool(true)]));
        let base = Base { tables: vec![Table { id: 9, name: "t".into(), records: vec![rec], ..Default::default() }], ..Default::default() };
        let (back, _) = decode(&encode(&base, &Dirty::default())).unwrap();
        let r = &back.tables[0].records[0];
        assert_eq!(r.get(1), &Value::Number(f64::INFINITY));
        assert_eq!(r.get(2), &Value::Number(f64::NEG_INFINITY));
        assert!(matches!(r.get(3), Value::Number(n) if n.is_nan()));
        assert_eq!(r.get(4), &Value::Number(0.1 + 0.2));
        assert_eq!(r.get(5), base.tables[0].records[0].get(5));
    }
}
