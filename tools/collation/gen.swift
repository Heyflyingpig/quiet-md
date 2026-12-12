// Makes crates/core/src/collation/<language>.bin: each character's place in the order the Finder
// lists names in (Foundation's localized compare, the Unicode Collation Algorithm with CLDR's
// tailorings: 拼音 for 简体中文, 笔画 for 繁體中文, Hangul before Hanja for 한국어…), with case, width
// and accents set aside. `fdl_core::natural` reads them. macOS only:
//   swiftc -O tools/collation/gen.swift -o /tmp/collation-gen && /tmp/collation-gen crates/core/src/collation
// Characters in order: U+0020–U+FFFF without U+007F–U+009F and the surrogates, then U+1F000–U+1FAFF
// (emoji); for each its rank, 0 for one the order skips (a combining mark, a joiner), equal ranks
// for equal characters (A and a, a and ａ, e and é). Written as the difference from the previous
// character's rank, zigzag LEB128, then raw DEFLATE.
import Foundation

let out = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "crates/core/src/collation")
var cps: [UInt32] = []
for c in UInt32(0x20)...UInt32(0xFFFF) where !(0x7F...0x9F).contains(c) && !(0xD800...0xDFFF).contains(c) { cps.append(c) }
for c in UInt32(0x1F000)...UInt32(0x1FAFF) { cps.append(c) }
let strs = cps.map { String(Character(Unicode.Scalar($0)!)) }
let opts: String.CompareOptions = [.caseInsensitive, .widthInsensitive, .diacriticInsensitive]
// Quiet's interface languages (settings::Lang), by the locale the Finder would sort them in;
// French sorts as English does (the same table, checked when made), so it has none of its own.
let langs = [("en", "en"), ("zh", "zh-Hans"), ("zh-TW", "zh-Hant"), ("ja", "ja"), ("ko", "ko"), ("es", "es"), ("ar", "ar"), ("tr", "tr"), ("vi", "vi")]
for (code, loc) in langs {
    let l = Locale(identifier: loc)
    let cmp = { (a: String, b: String) -> ComparisonResult in a.compare(b, options: opts, range: nil, locale: l) }
    var idx = Array(0..<strs.count)
    idx.sort { cmp(strs[$0], strs[$1]) == .orderedAscending }
    var rank = [Int](repeating: 0, count: strs.count)
    var r = 0
    var prev = -1
    for i in idx {
        if cmp(strs[i], "") == .orderedSame { continue }
        if prev < 0 || cmp(strs[prev], strs[i]) != .orderedSame { r += 1 }
        rank[i] = r
        prev = i
    }
    precondition(r < 0xFFFF)
    var bytes = Data()
    var p = 0
    for k in rank {
        let d = k - p
        p = k
        var z = UInt64(d < 0 ? (-d << 1) - 1 : d << 1)
        while z >= 0x80 { bytes.append(UInt8(z & 0x7F | 0x80)); z >>= 7 }
        bytes.append(UInt8(z))
    }
    let packed = try! (bytes as NSData).compressed(using: .zlib) as Data
    try! packed.write(to: out.appendingPathComponent("\(code).bin"))
    print(code, loc, r, packed.count)
}
