//! 근사 글자 전진 폭 표(em 단위).
//!
//! 출처: 한컴이 만든 PDF 실측 · 27쌍 · 측정일 2026-12-07/08 · 글자마다 표본 수는 생성 입력에.
//! 생성: `scripts/gen-advance-table.py` (손으로 고치지 말 것).
//! 표본이 모자라 채운 항목은 주석에 `[filled: ...]` 로 표시한다.

/// Printable ASCII (`U+0020..=U+007E`) advance widths as fractions of the EM.
const ASCII_ADVANCE_EM: [f64; 95] = [
    0.500, // U+0020 ' '
    0.304, // U+0021 '!' [filled: class:asciipunct]
    0.304, // U+0022 '"' [filled: class:asciipunct]
    0.304, // U+0023 '#' [filled: class:asciipunct]
    0.304, // U+0024 '$' [filled: class:asciipunct]
    0.304, // U+0025 '%' [filled: class:asciipunct]
    0.304, // U+0026 '&' [filled: class:asciipunct]
    0.304, // U+0027 '\'' [filled: class:asciipunct]
    0.304, // U+0028 '('
    0.301, // U+0029 ')'
    0.304, // U+002A '*' [filled: class:asciipunct]
    0.304, // U+002B '+' [filled: class:asciipunct]
    0.217, // U+002C ',' [filled: ungated(자간 거름 없이 모은 값)]
    0.413, // U+002D '-'
    0.220, // U+002E '.'
    0.398, // U+002F '/'
    0.550, // U+0030 '0'
    0.550, // U+0031 '1'
    0.550, // U+0032 '2'
    0.550, // U+0033 '3'
    0.554, // U+0034 '4'
    0.550, // U+0035 '5'
    0.550, // U+0036 '6'
    0.544, // U+0037 '7'
    0.550, // U+0038 '8'
    0.550, // U+0039 '9' [filled: ungated(자간 거름 없이 모은 값)]
    0.215, // U+003A ':' [filled: ungated(자간 거름 없이 모은 값)]
    0.304, // U+003B ';' [filled: class:asciipunct]
    0.304, // U+003C '<' [filled: class:asciipunct]
    0.304, // U+003D '=' [filled: class:asciipunct]
    0.304, // U+003E '>' [filled: class:asciipunct]
    0.304, // U+003F '?' [filled: class:asciipunct]
    0.304, // U+0040 '@' [filled: class:asciipunct]
    0.663, // U+0041 'A' [filled: ungated(자간 거름 없이 모은 값)]
    0.575, // U+0042 'B' [filled: ungated(자간 거름 없이 모은 값)]
    0.630, // U+0043 'C' [filled: ungated(자간 거름 없이 모은 값)]
    0.548, // U+0044 'D' [filled: class:upper]
    0.520, // U+0045 'E' [filled: ungated(자간 거름 없이 모은 값)]
    0.494, // U+0046 'F' [filled: ungated(자간 거름 없이 모은 값)]
    0.548, // U+0047 'G' [filled: class:upper]
    0.548, // U+0048 'H' [filled: class:upper]
    0.272, // U+0049 'I'
    0.548, // U+004A 'J' [filled: class:upper]
    0.590, // U+004B 'K' [filled: ungated(자간 거름 없이 모은 값)]
    0.548, // U+004C 'L' [filled: class:upper]
    0.904, // U+004D 'M' [filled: ungated(자간 거름 없이 모은 값)]
    0.548, // U+004E 'N' [filled: class:upper]
    0.771, // U+004F 'O'
    0.571, // U+0050 'P'
    0.548, // U+0051 'Q' [filled: class:upper]
    0.614, // U+0052 'R' [filled: ungated(자간 거름 없이 모은 값)]
    0.539, // U+0053 'S'
    0.530, // U+0054 'T'
    0.548, // U+0055 'U' [filled: class:upper]
    0.548, // U+0056 'V' [filled: class:upper]
    0.548, // U+0057 'W' [filled: class:upper]
    0.548, // U+0058 'X' [filled: class:upper]
    0.548, // U+0059 'Y' [filled: class:upper]
    0.548, // U+005A 'Z' [filled: class:upper]
    0.301, // U+005B '[' [filled: ungated(자간 거름 없이 모은 값)]
    0.304, // U+005C '\\' [filled: class:asciipunct]
    0.304, // U+005D ']' [filled: class:asciipunct]
    0.304, // U+005E '^' [filled: class:asciipunct]
    0.304, // U+005F '_' [filled: class:asciipunct]
    0.304, // U+0060 '`' [filled: class:asciipunct]
    0.520, // U+0061 'a'
    0.518, // U+0062 'b' [filled: class:lower]
    0.475, // U+0063 'c' [filled: ungated(자간 거름 없이 모은 값)]
    0.596, // U+0064 'd' [filled: ungated(자간 거름 없이 모은 값)]
    0.540, // U+0065 'e'
    0.518, // U+0066 'f' [filled: class:lower]
    0.596, // U+0067 'g' [filled: ungated(자간 거름 없이 모은 값)]
    0.518, // U+0068 'h' [filled: class:lower]
    0.239, // U+0069 'i' [filled: ungated(자간 거름 없이 모은 값)]
    0.518, // U+006A 'j' [filled: class:lower]
    0.510, // U+006B 'k'
    0.258, // U+006C 'l' [filled: ungated(자간 거름 없이 모은 값)]
    0.879, // U+006D 'm' [filled: ungated(자간 거름 없이 모은 값)]
    0.572, // U+006E 'n' [filled: ungated(자간 거름 없이 모은 값)]
    0.598, // U+006F 'o'
    0.594, // U+0070 'p' [filled: ungated(자간 거름 없이 모은 값)]
    0.518, // U+0071 'q' [filled: class:lower]
    0.360, // U+0072 'r'
    0.435, // U+0073 's'
    0.340, // U+0074 't'
    0.580, // U+0075 'u' [filled: ungated(자간 거름 없이 모은 값)]
    0.518, // U+0076 'v' [filled: class:lower]
    0.765, // U+0077 'w'
    0.518, // U+0078 'x' [filled: class:lower]
    0.518, // U+0079 'y' [filled: class:lower]
    0.518, // U+007A 'z' [filled: class:lower]
    0.304, // U+007B '{' [filled: class:asciipunct]
    0.304, // U+007C '|' [filled: class:asciipunct]
    0.304, // U+007D '}' [filled: class:asciipunct]
    0.695, // U+007E '~' [filled: ungated(자간 거름 없이 모은 값)]
];

/// Approximate advance width as a fraction of the EM.
///
/// - Space (`' '`) and tab (`'\t'`): `0.5`
/// - Printable ASCII (`U+0020..=U+007E`) and measured punctuation/symbols: table EM
/// - Hangul / Hanja / full-width glyphs (`crate::is_full_width`): `1.0`
/// - Everything else: `0.5`
pub fn approx_advance_em(ch: char) -> f64 {
    if ch == ' ' || ch == '\t' {
        return 0.5;
    }
    let cp = ch as u32;
    if (0x20..=0x7E).contains(&cp) {
        return ASCII_ADVANCE_EM[(cp - 0x20) as usize];
    }
    match ch {
        '\u{00B7}' => 0.220, // U+00B7 '·'
        '\u{2018}' => 0.230, // U+2018 '‘'
        '\u{2019}' => 0.238, // U+2019 '’'
        '\u{2022}' => 0.642, // U+2022 '•' [filled: ungated(자간 거름 없이 모은 값)]
        '\u{2027}' => 0.291, // U+2027 '‧'
        '\u{25CB}' => 1.000, // U+25CB '○' [filled: ungated(자간 거름 없이 모은 값)]
        '\u{300C}' => 0.550, // U+300C '「' [filled: ungated(자간 거름 없이 모은 값)]
        '\u{318D}' => 1.000, // U+318D 'ㆍ'
        _ if crate::is_full_width(ch) => 1.0,
        _ => 0.5,
    }
}
