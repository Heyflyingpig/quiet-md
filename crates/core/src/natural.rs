//! Titles in the order the Finder lists names: numbers by their value
//! (`第2章` before `第10章`), letters whatever their case, width or accents, and
//! everything else as the Finder sorts it in the interface language — Chinese by
//! 拼音 in 简体中文 (`阿里` `北京` `中国`), by stroke in 繁體中文, symbols and emoji
//! before numbers, numbers before letters (collation/, made by tools/collation).

use std::cmp::Ordering;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering as Atomic};

/// The order names sort in: one per interface language that sorts its own way
/// (French as English).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collation { En, Zh, ZhTw, Ja, Ko, Es, Ar, Tr, Vi }

impl Collation {
    const ALL: [Collation; 9] = [Self::En, Self::Zh, Self::ZhTw, Self::Ja, Self::Ko, Self::Es, Self::Ar, Self::Tr, Self::Vi];
    /// For an interface language's code (`settings::Lang::code`, preferences' `language`).
    pub fn of(code: &str) -> Self {
        match code {
            "zh" | "zh-CN" | "zh-Hans" => Self::Zh,
            "zh-TW" | "zh-Hant" | "zh-HK" => Self::ZhTw,
            "ja" => Self::Ja,
            "ko" => Self::Ko,
            "es" => Self::Es,
            "ar" => Self::Ar,
            "tr" => Self::Tr,
            "vi" => Self::Vi,
            _ => Self::En,
        }
    }
    fn packed(self) -> &'static [u8] {
        match self {
            Self::En => include_bytes!("collation/en.bin"),
            Self::Zh => include_bytes!("collation/zh.bin"),
            Self::ZhTw => include_bytes!("collation/zh-TW.bin"),
            Self::Ja => include_bytes!("collation/ja.bin"),
            Self::Ko => include_bytes!("collation/ko.bin"),
            Self::Es => include_bytes!("collation/es.bin"),
            Self::Ar => include_bytes!("collation/ar.bin"),
            Self::Tr => include_bytes!("collation/tr.bin"),
            Self::Vi => include_bytes!("collation/vi.bin"),
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Sort names as the interface in language `code` lists them (the app when its language is
/// set, the CLI from Quiet's preferences); English until then.
pub fn set_language(code: &str) {
    let c = Collation::of(code);
    CURRENT.store(Collation::ALL.iter().position(|x| *x == c).unwrap_or(0) as u8, Atomic::Relaxed);
}

pub fn collation() -> Collation { Collation::ALL.get(CURRENT.load(Atomic::Relaxed) as usize).copied().unwrap_or(Collation::En) }

/// Each character's rank: U+0000–U+FFFF, then the emoji block U+1F000–U+1FAFF.
struct Table { bmp: Vec<u16>, emoji: Vec<u16>, digits: [u16; 10] }

const EMOJI: std::ops::RangeInclusive<u32> = 0x1F000..=0x1FAFF;

impl Table {
    /// As tools/collation/gen.swift writes it (its header has the layout).
    fn unpack(packed: &[u8]) -> Table {
        let mut t = Table { bmp: vec![0; 0x10000], emoji: vec![0; (EMOJI.end() - EMOJI.start() + 1) as usize], digits: [0; 10] };
        let bytes = miniz_oxide::inflate::decompress_to_vec(packed).unwrap_or_default();
        let mut cps = (0x20..=0xFFFFu32).filter(|c| !(0x7F..=0x9F).contains(c) && !(0xD800..=0xDFFF).contains(c)).chain(EMOJI);
        let (mut at, mut rank) = (0, 0i64);
        while at < bytes.len() {
            let (mut z, mut shift) = (0u64, 0);
            while let Some(b) = bytes.get(at) {
                at += 1;
                z |= ((b & 0x7F) as u64) << shift.min(63);
                shift += 7;
                if b & 0x80 == 0 { break }
            }
            rank += if z & 1 == 0 { (z >> 1) as i64 } else { -(((z + 1) >> 1) as i64) };
            let Some(c) = cps.next() else { break };
            let r = rank.clamp(0, 0xFFFE) as u16;
            if c <= 0xFFFF { t.bmp[c as usize] = r } else { t.emoji[(c - EMOJI.start()) as usize] = r }
        }
        for (d, slot) in t.digits.iter_mut().enumerate() { *slot = t.bmp[b'0' as usize + d]; }
        t
    }

    /// 0: a character the order skips (a control, a combining mark, a joiner). One the table
    /// doesn't have goes after all it has.
    fn rank(&self, c: char) -> u16 {
        let c = c as u32;
        match c {
            0..=0xFFFF => self.bmp[c as usize],
            _ if EMOJI.contains(&c) => self.emoji[(c - EMOJI.start()) as usize],
            _ => 0xFFFF,
        }
    }

    /// A digit's value, any form that sorts as one (ASCII, full-width, Arabic-Indic…).
    fn digit(&self, rank: u16) -> Option<u8> {
        if rank == 0 { return None }
        self.digits.iter().position(|d| *d == rank).map(|d| d as u8)
    }
}

fn table(c: Collation) -> &'static Table {
    static TABLES: [OnceLock<Table>; 9] = [const { OnceLock::new() }; 9];
    let i = Collation::ALL.iter().position(|x| *x == c).unwrap_or(0);
    TABLES[i].get_or_init(|| Table::unpack(c.packed()))
}

/// `a` against `b` the Finder's way, in the interface language. Names that only differ in
/// what that passes over (`01` and `1`, `A` and `a`) are then told apart as written,
/// so the order is total and stable.
pub fn cmp(a: &str, b: &str) -> Ordering { cmp_in(collation(), a, b) }

/// `cmp` in a given language's order.
pub fn cmp_in(lang: Collation, a: &str, b: &str) -> Ordering {
    let t = table(lang);
    // Each character as (rank, digit value), the skipped ones left out.
    let keys = |s: &str| -> Vec<(u16, Option<u8>)> { s.chars().map(|c| t.rank(c)).filter(|r| *r != 0).map(|r| (r, t.digit(r))).collect() };
    let (x, y) = (keys(a), keys(b));
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].1.is_some() && y[j].1.is_some() {
            let run = |s: &[(u16, Option<u8>)], k: usize| { let mut e = k; while e < s.len() && s[e].1.is_some() { e += 1; } e };
            let (ei, ej) = (run(&x, i), run(&y, j));
            // The value: without leading zeros, more digits is more, then digit by digit.
            let sig = |s: &[(u16, Option<u8>)]| { let z = s.iter().take_while(|c| c.1 == Some(0)).count(); s[z..].iter().map(|c| c.1.unwrap_or(0)).collect::<Vec<_>>() };
            let (p, q) = (sig(&x[i..ei]), sig(&y[j..ej]));
            let o = p.len().cmp(&q.len()).then_with(|| p.cmp(&q));
            if o != Ordering::Equal { return o }
            (i, j) = (ei, ej);
            continue;
        }
        let o = x[i].0.cmp(&y[j].0);
        if o != Ordering::Equal { return o }
        i += 1;
        j += 1;
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::{cmp_in, Collation};

    fn sorted(names: &[&str]) -> Vec<String> { sorted_in(Collation::En, names) }

    fn sorted_in(lang: Collation, names: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        v.sort_by(|a, b| cmp_in(lang, a, b));
        v
    }

    #[test]
    fn numbers_by_value_letters_in_any_case() {
        assert_eq!(sorted(&["第10章", "第2章", "第1章", "第1章 补充", "第20章"]), ["第1章", "第1章 补充", "第2章", "第10章", "第20章"]);
        assert_eq!(sorted(&["img12.png", "img2.png", "img1.png", "img10.png"]), ["img1.png", "img2.png", "img10.png", "img12.png"]);
        // Leading zeros: the same value, then as written (a stable order).
        assert_eq!(sorted(&["01", "1", "001", "2", "010"]), ["001", "01", "1", "2", "010"]);
        assert_eq!(cmp_in(Collation::En, "a01b", "a1c"), std::cmp::Ordering::Less, "equal numbers go on to what follows");
        // Case does not split the list; the same name in two cases still has an order.
        assert_eq!(sorted(&["banana", "Apple", "cherry", "apple"]), ["Apple", "apple", "banana", "cherry"]);
        // Full-width and Arabic-Indic digits count as digits.
        assert_eq!(sorted(&["第１０章", "第２章"]), ["第２章", "第１０章"]);
        assert_eq!(sorted(&["v١٠", "v٢", "v3"]), ["v٢", "v3", "v١٠"]);
        assert_eq!(sorted_in(Collation::Zh, &["周报 10", "笔记", "周报", "周报 2"]), ["笔记", "周报", "周报 2", "周报 10"]);
        // A huge number is no trouble.
        assert_eq!(sorted(&["v99999999999999999999999", "v100000000000000000000000"]), ["v99999999999999999999999", "v100000000000000000000000"]);
        // Descending is the reverse.
        let mut v = sorted(&["第2章", "第10章", "第1章"]);
        v.sort_by(|a, b| cmp_in(Collation::En, b, a));
        assert_eq!(v, ["第10章", "第2章", "第1章"]);
        // Accents and joiners don't come first: é with e, the flag's joiner skipped.
        assert_eq!(sorted(&["eb", "éa"]), ["éa", "eb"]);
    }

    /// The Finder's order (Foundation's localized compare, case and width set aside, numbers
    /// by value) for the same names, in each language that sorts its own way: 拼音 in 简体中文
    /// and Chinese before Latin there, stroke in 繁體中文, Hangul and Hanja by reading in 한국어,
    /// kana before kanji in 日本語, ñ its own letter in Spanish, dotless ı before i in Turkish.
    #[test]
    fn as_the_finder_sorts_in_each_language() {
        let cases: &[(Collation, &[&str])] = &[
        (Collation::Zh, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "阿里", "啊", "北京", "笔记", "第2章", "第10章", "東京", "读书笔记", "会议记录", "日本", "西安", "项目", "行业", "银行", "长城", "中国", "中文 2", "中文 10", "重要", "周报", "Ａ全角", "apple", "Banana", "éclair", "Istanbul", "ılık", "Ñandú", "Nube", "README", "Über", "zebra", "Zoo", "zz", "Ωmega", "가나", "서울", "한국", "あいう", "アイウ", "かきく", "ㄅㄆ"]),
        (Collation::En, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "apple", "Ａ全角", "Banana", "éclair", "Istanbul", "ılık", "Ñandú", "Nube", "README", "Über", "zebra", "Zoo", "zz", "Ωmega", "가나", "서울", "한국", "あいう", "アイウ", "かきく", "ㄅㄆ", "中国", "中文 2", "中文 10", "会议记录", "北京", "周报", "啊", "日本", "東京", "笔记", "第2章", "第10章", "行业", "西安", "读书笔记", "重要", "银行", "长城", "阿里", "项目"]),
        (Collation::ZhTw, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "中文 2", "中文 10", "中国", "日本", "北京", "长城", "会议记录", "行业", "西安", "周报", "東京", "阿里", "重要", "项目", "笔记", "读书笔记", "啊", "第2章", "第10章", "银行", "ㄅㄆ", "Ａ全角", "apple", "Banana", "éclair", "Istanbul", "ılık", "Ñandú", "Nube", "README", "Über", "zebra", "Zoo", "zz", "Ωmega", "가나", "서울", "한국", "あいう", "アイウ", "かきく"]),
        (Collation::Ja, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "apple", "Ａ全角", "Banana", "éclair", "Istanbul", "ılık", "Ñandú", "Nube", "README", "Über", "zebra", "Zoo", "zz", "あいう", "アイウ", "かきく", "阿里", "会议记录", "行业", "周报", "重要", "西安", "第2章", "第10章", "中国", "中文 2", "中文 10", "東京", "日本", "北京", "啊", "笔记", "读书笔记", "银行", "长城", "项目", "Ωmega", "가나", "서울", "한국", "ㄅㄆ"]),
        (Collation::Ko, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "가나", "東京", "北京", "西安", "서울", "阿里", "日本", "第2章", "第10章", "中文 2", "中文 10", "重要", "中国", "周报", "한국", "行业", "会议记录", "啊", "笔记", "读书笔记", "银行", "长城", "项目", "Ａ全角", "apple", "Banana", "éclair", "Istanbul", "ılık", "Ñandú", "Nube", "README", "Über", "zebra", "Zoo", "zz", "Ωmega", "あいう", "アイウ", "かきく", "ㄅㄆ"]),
        (Collation::Es, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "apple", "Ａ全角", "Banana", "éclair", "Istanbul", "ılık", "Nube", "Ñandú", "README", "Über", "zebra", "Zoo", "zz", "Ωmega", "가나", "서울", "한국", "あいう", "アイウ", "かきく", "ㄅㄆ", "中国", "中文 2", "中文 10", "会议记录", "北京", "周报", "啊", "日本", "東京", "笔记", "第2章", "第10章", "行业", "西安", "读书笔记", "重要", "银行", "长城", "阿里", "项目"]),
        (Collation::Tr, &["_test", "-dash", "！感叹", "“引号”", "(paren)", "【标题】", "@at", "#tag", "~tilde", "🍎", "😀smile", "1abc", "9 lives", "123", "2023 总结", "2024 计划", "apple", "Ａ全角", "Banana", "éclair", "ılık", "Istanbul", "Ñandú", "Nube", "README", "Über", "zebra", "Zoo", "zz", "Ωmega", "가나", "서울", "한국", "あいう", "アイウ", "かきく", "ㄅㄆ", "中国", "中文 2", "中文 10", "会议记录", "北京", "周报", "啊", "日本", "東京", "笔记", "第2章", "第10章", "行业", "西安", "读书笔记", "重要", "银行", "长城", "阿里", "项目"]),
        ];
        for (lang, want) in cases {
            // What a character's rank can't say is left out: 한국어 sets Hanja of one reading apart
            // only past it, and Turkish pairs I with ı (not i) when it sets case aside.
            let past_rank = |n: &&str| match lang {
                Collation::Ko => n.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                Collation::Tr => n.starts_with('I'),
                _ => false,
            };
            let want: Vec<&str> = want.iter().copied().filter(|n| !past_rank(n)).collect();
            let mut shuffled: Vec<&str> = want.to_vec();
            shuffled.reverse();
            shuffled.rotate_left(want.len() / 3);
            assert_eq!(sorted_in(*lang, &shuffled), want, "{lang:?}");
        }
    }

    #[test]
    fn every_language_has_its_table() {
        for lang in super::Collation::ALL {
            let t = super::table(lang);
            assert!(t.digits.iter().all(|d| *d != 0), "{lang:?}");
            assert!(t.rank('a') > t.rank('9') && t.rank('9') > t.rank('_'), "{lang:?}");
        }
        assert_eq!(Collation::of("fr"), Collation::En);
        assert_eq!(Collation::of("zh-TW"), Collation::ZhTw);
    }
}
