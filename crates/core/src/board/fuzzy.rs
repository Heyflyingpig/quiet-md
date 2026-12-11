//! The command palette's matching, after Excalidraw
//! `components/CommandPalette/CommandPalette.tsx` @ 3a317b5 and what it
//! uses: `deburr.ts` (lodash's, letters folded one to one) and the `fuzzy`
//! package 0.1.3's `match` / `filter` (the pattern's letters in order,
//! anywhere; a run of consecutive letters scores 1, 3, 7 … per letter,
//! summed; an exact match scores infinitely; ties keep the list's order).
//! Differs: chars, not UTF-16 units.

/// `deburredLetters`: Latin-1 Supplement and Latin Extended-A letters to one
/// plain letter each (indices stay where they were).
fn deburr_char(c: char) -> Option<char> {
    Some(match c {
        'À'..='Å' => 'A', 'à'..='å' => 'a', 'Ç' => 'C', 'ç' => 'c', 'Ð' => 'D', 'ð' => 'd',
        'È'..='Ë' => 'E', 'è'..='ë' => 'e', 'Ì'..='Ï' => 'I', 'ì'..='ï' => 'i', 'Ñ' => 'N', 'ñ' => 'n',
        'Ò'..='Ö' | 'Ø' => 'O', 'ò'..='ö' | 'ø' => 'o', 'Ù'..='Ü' => 'U', 'ù'..='ü' => 'u',
        'Ý' => 'Y', 'ý' | 'ÿ' => 'y', 'Æ' => 'E', 'æ' => 'e', 'Þ' => 'T', 'þ' => 't', 'ß' => 's',
        '\u{100}' | '\u{102}' | '\u{104}' => 'A', '\u{101}' | '\u{103}' | '\u{105}' => 'a',
        '\u{106}' | '\u{108}' | '\u{10a}' | '\u{10c}' => 'C', '\u{107}' | '\u{109}' | '\u{10b}' | '\u{10d}' => 'c',
        '\u{10e}' | '\u{110}' => 'D', '\u{10f}' | '\u{111}' => 'd',
        '\u{112}' | '\u{114}' | '\u{116}' | '\u{118}' | '\u{11a}' => 'E', '\u{113}' | '\u{115}' | '\u{117}' | '\u{119}' | '\u{11b}' => 'e',
        '\u{11c}' | '\u{11e}' | '\u{120}' | '\u{122}' => 'G', '\u{11d}' | '\u{11f}' | '\u{121}' | '\u{123}' => 'g',
        '\u{124}' | '\u{126}' => 'H', '\u{125}' | '\u{127}' => 'h',
        '\u{128}' | '\u{12a}' | '\u{12c}' | '\u{12e}' | '\u{130}' => 'I', '\u{129}' | '\u{12b}' | '\u{12d}' | '\u{12f}' | '\u{131}' => 'i',
        '\u{134}' => 'J', '\u{135}' => 'j', '\u{136}' => 'K', '\u{137}' | '\u{138}' => 'k',
        '\u{139}' | '\u{13b}' | '\u{13d}' | '\u{13f}' | '\u{141}' => 'L', '\u{13a}' | '\u{13c}' | '\u{13e}' | '\u{140}' | '\u{142}' => 'l',
        '\u{143}' | '\u{145}' | '\u{147}' | '\u{14a}' => 'N', '\u{144}' | '\u{146}' | '\u{148}' | '\u{14b}' => 'n',
        '\u{14c}' | '\u{14e}' | '\u{150}' => 'O', '\u{14d}' | '\u{14f}' | '\u{151}' => 'o',
        '\u{154}' | '\u{156}' | '\u{158}' => 'R', '\u{155}' | '\u{157}' | '\u{159}' => 'r',
        '\u{15a}' | '\u{15c}' | '\u{15e}' | '\u{160}' => 'S', '\u{15b}' | '\u{15d}' | '\u{15f}' | '\u{161}' => 's',
        '\u{162}' | '\u{164}' | '\u{166}' => 'T', '\u{163}' | '\u{165}' | '\u{167}' => 't',
        '\u{168}' | '\u{16a}' | '\u{16c}' | '\u{16e}' | '\u{170}' | '\u{172}' => 'U', '\u{169}' | '\u{16b}' | '\u{16d}' | '\u{16f}' | '\u{171}' | '\u{173}' => 'u',
        '\u{174}' => 'W', '\u{175}' => 'w', '\u{176}' | '\u{178}' => 'Y', '\u{177}' => 'y',
        '\u{179}' | '\u{17b}' | '\u{17d}' => 'Z', '\u{17a}' | '\u{17c}' | '\u{17e}' => 'z',
        '\u{132}' => 'I', '\u{133}' => 'i', '\u{152}' => 'E', '\u{153}' => 'e', '\u{149}' => 'n', '\u{17f}' => 's',
        _ => return None,
    })
}

/// `deburr`: the letters above folded, combining marks (U+0300–036F,
/// U+FE20–FE2F, U+20D0–20FF) dropped.
pub fn deburr(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '\u{300}'..='\u{36f}' | '\u{fe20}'..='\u{fe2f}' | '\u{20d0}'..='\u{20ff}')).map(|c| deburr_char(c).unwrap_or(c)).collect()
}

/// What a command is matched against: `deburr(label.toLocaleLowerCase())`
/// and its keywords.
pub fn haystack(label: &str, keywords: &[&str]) -> String { format!("{} {}", deburr(&label.to_lowercase()), keywords.join(" ")) }

/// The typed query as the palette matches it: lower case, without `<>_| -`, deburred.
pub fn palette_query(q: &str) -> String { deburr(&q.to_lowercase().chars().filter(|c| !"<>_| -".contains(*c)).collect::<String>()) }

/// `fuzzy.match` (case-insensitive): the score, None when the pattern's letters aren't all in `s` in order.
pub fn fuzzy_match(pattern: &str, s: &str) -> Option<f64> {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let lower = s.to_lowercase();
    let (mut pi, mut total, mut cur) = (0usize, 0f64, 0f64);
    for c in lower.chars() {
        if p.get(pi) == Some(&c) { pi += 1; cur = 2. * cur + 1.; } else { cur = 0.; }
        total += cur;
    }
    (pi == p.len()).then(|| if lower == p.iter().collect::<String>() { f64::INFINITY } else { total })
}

/// `fuzzy.filter` then the palette's sort: the indices of the haystacks that
/// match, best first, ties in their order.
pub fn filter(pattern: &str, haystacks: &[String]) -> Vec<usize> {
    let mut hits: Vec<(usize, f64)> = haystacks.iter().enumerate().filter_map(|(i, h)| fuzzy_match(pattern, h).map(|s| (i, s))).collect();
    hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    hits.into_iter().map(|h| h.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deburrs() {
        assert_eq!(deburr("déjà vu"), "deja vu");
        assert_eq!(deburr("Æsop Œuvre straße"), "Esop Euvre strase");
        assert_eq!(deburr("e\u{301}"), "e");
        assert_eq!(deburr("矩形"), "矩形");
    }

    #[test]
    fn scores_like_fuzzy() {
        // consecutive letters: 1 + 3 + 7 + 15, then the run's total stays (`totalScore += 0` after)
        assert_eq!(fuzzy_match("rect", "rectangle"), Some(1. + 3. + 7. + 15.));
        assert_eq!(fuzzy_match("rt", "rect"), Some(1. + 0. + 0. + 1.));
        assert_eq!(fuzzy_match("abc", "ab"), None);
        assert_eq!(fuzzy_match("abc", "ABC"), Some(f64::INFINITY));
        assert_eq!(palette_query("Zoom-In_<x>"), "zoominx");
    }

    #[test]
    fn filters_best_first() {
        let h: Vec<String> = ["reset the canvas", "rectangle toolbar", "redo", "select all"].iter().map(|s| s.to_string()).collect();
        assert_eq!(filter("rect", &h), [1]);
        assert_eq!(filter("re", &h), [0, 1, 2]);
        assert_eq!(filter("sel", &h), [3]);
    }
}
