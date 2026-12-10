//! 填充柄 (#599): the selection's corner dragged down or up over more rows. Each column goes on
//! from what it holds, as Excel, WPS and 飞书's sheets do: numbers by their step (one number by
//! 1), dates by theirs (one date by a day; the same day of evenly spaced months by months), text
//! ending in a number by that number (第1章 → 第2章, keeping 001's width), weekdays and months by
//! their names; anything else, and every column with `Fill::Copy`, is repeated as it is.

use super::model::*;
use super::field::{date_ms, date_parts};

const DAY: i64 = 86_400_000;

/// What the dragged rows get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Each column's run carried on where it has one (the default).
    Series,
    /// The source rows repeated.
    Copy,
}

/// Names that follow each other round (Excel's built-in lists).
const LISTS: &[&[&str]] = &[
    &["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
    &["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"],
    &["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
    &["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    &["一月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "十一月", "十二月"],
    &["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
    &["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
    &["第一季度", "第二季度", "第三季度", "第四季度"],
    &["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"],
    &["子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥"],
];

/// The `n` values after `src` (a column's source cells, top to bottom) in field `f`: the first
/// is the nearest the source, below its last cell (`up`: above its first, going back).
pub fn series(f: &Field, src: &[Value], n: usize, up: bool, mode: Fill) -> Vec<Value> {
    if src.is_empty() || n == 0 { return vec![] }
    let repeat = |k: usize| if up { src[(src.len() - 1) - (k % src.len())].clone() } else { src[k % src.len()].clone() };
    if mode == Fill::Copy { return (0..n).map(repeat).collect() }
    // the values in the drag's own direction, the last the nearest the new ones
    let ordered: Vec<&Value> = if up { src.iter().rev().collect() } else { src.iter().collect() };
    let one = ordered.len() == 1;
    if let Some(ns) = ordered.iter().map(|v| match v { Value::Number(x) => Some(*x), _ => None }).collect::<Option<Vec<f64>>>() {
        // one progress or rating goes on as it is: a step of 1 is 100% or a star
        let step = if one { matches!(f.ty, FieldType::Number | FieldType::Currency).then_some(if up { -1. } else { 1. }) } else { even(&ns) };
        if let Some(step) = step {
            let last = ns[ns.len() - 1];
            return (1..=n).map(|k| {
                let x = round(last + step * k as f64);
                Value::Number(if f.ty == FieldType::Rating { x.clamp(0., f.stars() as f64) } else { x })
            }).collect();
        }
        return (0..n).map(repeat).collect();
    }
    if let Some(ds) = ordered.iter().map(|v| match v { Value::Date(x) => Some(*x), _ => None }).collect::<Option<Vec<i64>>>() {
        let last = ds[ds.len() - 1];
        if one { let step = if up { -DAY } else { DAY }; return (1..=n).map(|k| Value::Date(last + step * k as i64)).collect() }
        if let Some(m) = months(&ds) {
            let (y, mo, d, h, mi) = date_parts(last);
            return (1..=n).map(|k| {
                let at = y * 12 + (mo as i64 - 1) + m * k as i64;
                let (y, mo) = (at.div_euclid(12), at.rem_euclid(12) as u32 + 1);
                // the 31st of a shorter month is its last day, as Excel's
                Value::Date(date_ms(y, mo, d.min(month_len(y, mo)), h, mi))
            }).collect();
        }
        let steps: Vec<i64> = ds.windows(2).map(|w| w[1] - w[0]).collect();
        if steps.iter().all(|s| *s == steps[0]) { return (1..=n).map(|k| Value::Date(last + steps[0] * k as i64)).collect() }
        return (0..n).map(repeat).collect();
    }
    if let Some(ts) = ordered.iter().map(|v| match v { Value::Text(s) => Some(s.as_str()), _ => None }).collect::<Option<Vec<&str>>>() {
        if let Some(out) = names(&ts, n, up) { return out.into_iter().map(Value::Text).collect() }
        if let Some(out) = numbered(&ts, n, up) { return out.into_iter().map(Value::Text).collect() }
    }
    (0..n).map(repeat).collect()
}

/// The common step of `ns`, if they go up or down evenly.
fn even(ns: &[f64]) -> Option<f64> {
    let step = ns[1] - ns[0];
    let tol = 1e-9 * ns.iter().fold(1f64, |m, x| m.max(x.abs()));
    ns.windows(2).all(|w| ((w[1] - w[0]) - step).abs() <= tol).then_some(step)
}

/// A float's sum shown as typed (0.1 + 0.2 is 0.3), to 10 places.
fn round(x: f64) -> f64 { (x * 1e10).round() / 1e10 }

/// The months between dates on one day of the month, the same time, evenly spaced: 1 Jan, 1 Feb …
fn months(ds: &[i64]) -> Option<i64> {
    let parts: Vec<_> = ds.iter().map(|d| date_parts(*d)).collect();
    let (_, _, d0, h0, m0) = parts[0];
    if parts.iter().any(|(_, _, d, h, m)| (*d, *h, *m) != (d0, h0, m0)) { return None }
    let idx: Vec<i64> = parts.iter().map(|(y, m, ..)| y * 12 + *m as i64).collect();
    let step = idx[1] - idx[0];
    (step != 0 && idx.windows(2).all(|w| w[1] - w[0] == step)).then_some(step)
}

fn month_len(y: i64, m: u32) -> u32 {
    match m { 2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 }
}

/// Names of one list (周一, 二月 …), each the next after the one before: on round the list.
fn names(ts: &[&str], n: usize, up: bool) -> Option<Vec<String>> {
    LISTS.iter().find_map(|list| {
        let at: Vec<usize> = ts.iter().map(|t| list.iter().position(|x| x == &t.trim())).collect::<Option<_>>()?;
        let len = list.len() as i64;
        let step = if at.len() == 1 { if up { len - 1 } else { 1 } } else { (at[1] as i64 - at[0] as i64).rem_euclid(len) };
        if at.windows(2).any(|w| (w[1] as i64 - w[0] as i64).rem_euclid(len) != step) { return None }
        let last = *at.last()? as i64;
        Some((1..=n as i64).map(|k| list[(last + step * k).rem_euclid(len) as usize].to_string()).collect())
    })
}

/// Text with a number in it, the same around it each time (第1章, A-007): the last number goes on by
/// its step (1 for one cell; 往上 down by 1), kept as wide as it was written (007 → 008).
fn numbered(ts: &[&str], n: usize, up: bool) -> Option<Vec<String>> {
    let parts: Vec<(&str, &str, &str)> = ts.iter().map(|t| split_number(t)).collect::<Option<_>>()?;
    let (pre, _, post) = parts[0];
    if parts.iter().any(|(a, _, c)| (*a, *c) != (pre, post)) { return None }
    let nums: Vec<i64> = parts.iter().map(|(_, d, _)| d.parse().ok()).collect::<Option<_>>()?;
    let step = if nums.len() == 1 { if up { -1 } else { 1 } } else { nums[1] - nums[0] };
    if nums.windows(2).any(|w| w[1] - w[0] != step) { return None }
    let width = parts.iter().filter(|(_, d, _)| d.starts_with('0') && d.len() > 1).map(|(_, d, _)| d.len()).max().unwrap_or(0);
    let last = *nums.last()?;
    Some((1..=n as i64).map(|k| {
        let x = last + step * k;
        // Excel stops at 0 rather than write a minus sign into the text
        let x = x.max(0);
        format!("{pre}{x:0width$}{post}")
    }).collect())
}

/// `t` around its last run of ASCII digits (at most 15 of them, to stay an i64).
fn split_number(t: &str) -> Option<(&str, &str, &str)> {
    let end = t.rfind(|c: char| c.is_ascii_digit())? + 1;
    let start = t[..end].char_indices().rev().find(|(_, c)| !c.is_ascii_digit()).map_or(0, |(i, c)| i + c.len_utf8());
    (end - start <= 15).then(|| (&t[..start], &t[start..end], &t[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(ty: FieldType) -> Field { Field { id: 1, name: "x".into(), ty, opts: FieldOpts::default(), desc: String::new() } }
    fn texts(v: Vec<Value>) -> Vec<String> { v.into_iter().map(|v| match v { Value::Text(s) => s, v => format!("{v:?}") }).collect() }
    fn t(s: &str) -> Value { Value::Text(s.into()) }

    #[test]
    fn numbers_go_on_by_their_step() {
        let f = field(FieldType::Number);
        assert_eq!(series(&f, &[Value::Number(1.)], 3, false, Fill::Series), [Value::Number(2.), Value::Number(3.), Value::Number(4.)]);
        assert_eq!(series(&f, &[Value::Number(10.), Value::Number(8.)], 2, false, Fill::Series), [Value::Number(6.), Value::Number(4.)]);
        assert_eq!(series(&f, &[Value::Number(0.1), Value::Number(0.2)], 1, false, Fill::Series), [Value::Number(0.3)]);
        // dragged up: back from the first
        assert_eq!(series(&f, &[Value::Number(5.), Value::Number(6.)], 2, true, Fill::Series), [Value::Number(4.), Value::Number(3.)]);
        assert_eq!(series(&f, &[Value::Number(5.)], 1, true, Fill::Series), [Value::Number(4.)]);
        // uneven: repeated
        assert_eq!(series(&f, &[Value::Number(1.), Value::Number(5.), Value::Number(6.)], 4, false, Fill::Series), [Value::Number(1.), Value::Number(5.), Value::Number(6.), Value::Number(1.)]);
        assert_eq!(series(&f, &[Value::Number(1.)], 2, false, Fill::Copy), [Value::Number(1.), Value::Number(1.)]);
        // one progress stays; ratings stop at the last star
        assert_eq!(series(&field(FieldType::Progress), &[Value::Number(0.5)], 1, false, Fill::Series), [Value::Number(0.5)]);
        assert_eq!(series(&field(FieldType::Rating), &[Value::Number(3.), Value::Number(4.)], 2, false, Fill::Series), [Value::Number(5.), Value::Number(5.)]);
    }

    #[test]
    fn dates_go_on_by_days_or_months() {
        let f = field(FieldType::Date);
        let d = |y, m, dd| Value::Date(date_ms(y, m, dd, 0, 0));
        assert_eq!(series(&f, &[d(2026, 12, 31)], 2, false, Fill::Series), [d(2027, 1, 1), d(2027, 1, 2)]);
        assert_eq!(series(&f, &[d(2026, 12, 1), d(2026, 12, 8)], 1, false, Fill::Series), [d(2026, 12, 15)]);
        assert_eq!(series(&f, &[d(2026, 11, 30), d(2026, 12, 30)], 2, false, Fill::Series), [d(2027, 1, 30), d(2027, 2, 28)]);
        assert_eq!(series(&f, &[d(2026, 1, 1)], 1, true, Fill::Series), [d(2025, 12, 31)]);
    }

    #[test]
    fn text_goes_on_by_its_number_or_its_name() {
        let f = field(FieldType::Text);
        assert_eq!(texts(series(&f, &[t("第1章")], 2, false, Fill::Series)), ["第2章", "第3章"]);
        assert_eq!(texts(series(&f, &[t("A-007")], 1, false, Fill::Series)), ["A-008"]);
        assert_eq!(texts(series(&f, &[t("v2"), t("v4")], 2, false, Fill::Series)), ["v6", "v8"]);
        assert_eq!(texts(series(&f, &[t("第1章")], 2, true, Fill::Series)), ["第0章", "第0章"]);
        assert_eq!(texts(series(&f, &[t("周六")], 3, false, Fill::Series)), ["周日", "周一", "周二"]);
        assert_eq!(texts(series(&f, &[t("Jan"), t("Mar")], 2, false, Fill::Series)), ["May", "Jul"]);
        assert_eq!(texts(series(&f, &[t("周一")], 1, true, Fill::Series)), ["周日"]);
        // no number, or different words round it: repeated
        assert_eq!(texts(series(&f, &[t("待办"), t("完成")], 3, false, Fill::Series)), ["待办", "完成", "待办"]);
        assert_eq!(texts(series(&f, &[t("a1"), t("b2")], 1, false, Fill::Series)), ["a1"]);
        assert_eq!(texts(series(&f, &[t("待办"), t("完成")], 3, true, Fill::Series)), ["完成", "待办", "完成"]);
        assert_eq!(texts(series(&f, &[t("第1章")], 1, false, Fill::Copy)), ["第1章"]);
    }
}
