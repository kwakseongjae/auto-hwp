#!/usr/bin/env python3
"""Generate crates/hwp-typeset/src/advance_table.rs from an advance-table JSON file.

Usage:
    python3 scripts/gen-advance-table.py <path/to/advance-table.json> [-o <output.rs>]

Only uses the Python standard library and produces deterministic output for a given input.
"""

import argparse
import json
from pathlib import Path
import sys


ASCII_START = 0x20
ASCII_END = 0x7E
DEFAULT_FALLBACK_EM = 0.5


def parse_codepoint(key):
    if not key.startswith("U+"):
        return None
    hex_part = key[2:]
    if not hex_part:
        return None
    try:
        return int(hex_part, 16)
    except ValueError:
        return None


def format_em(value):
    rounded = round(float(value), 3)
    return "{:.3f}".format(rounded)


def format_char_label(cp):
    ch = chr(cp)
    if ch == "\\":
        return "'\\\\'"
    if ch == "'":
        return "'\\''"
    return "'{}'".format(ch)


def format_comment(cp, entry):
    base = "U+{:04X} {}".format(cp, format_char_label(cp))
    filled = entry.get("filled") if entry else None
    if filled:
        return "{} [filled: {}]".format(base, filled)
    return base


def format_measured_date(raw_date):
    if raw_date == "2026-12-08":
        return "2026-12-07/08"
    return raw_date or "unknown"


def generate_rust(data):
    default_table = data.get("default")
    if not isinstance(default_table, dict):
        raise ValueError("input JSON must contain a 'default' object")

    pairs = data.get("pairs", 0)
    measured_date = format_measured_date(str(data.get("measuredAt", "")))

    ascii_entries = {}
    extra_entries = []

    for key, entry in default_table.items():
        cp = parse_codepoint(key)
        if cp is None:
            continue
        if not isinstance(entry, dict) or "em" not in entry:
            raise ValueError("entry {} is missing 'em'".format(key))
        if ASCII_START <= cp <= ASCII_END:
            ascii_entries[cp] = entry
        else:
            extra_entries.append((cp, entry))

    extra_entries.sort(key=lambda item: item[0])

    lines = [
        "//! 근사 글자 전진 폭 표(em 단위).",
        "//!",
        "//! 출처: 한컴이 만든 PDF 실측 · {}쌍 · 측정일 {} · 글자마다 표본 수는 생성 입력에.".format(
            pairs, measured_date
        ),
        "//! 생성: `scripts/gen-advance-table.py` (손으로 고치지 말 것).",
        "//! 표본이 모자라 채운 항목은 주석에 `[filled: ...]` 로 표시한다.",
        "",
        "/// Printable ASCII (`U+0020..=U+007E`) advance widths as fractions of the EM.",
        "const ASCII_ADVANCE_EM: [f64; {}] = [".format(ASCII_END - ASCII_START + 1),
    ]

    for cp in range(ASCII_START, ASCII_END + 1):
        entry = ascii_entries.get(cp)
        em_str = format_em(entry["em"]) if entry is not None else format_em(DEFAULT_FALLBACK_EM)
        comment = format_comment(cp, entry)
        lines.append("    {}, // {}".format(em_str, comment))

    lines.extend(
        [
            "];",
            "",
            "/// Approximate advance width as a fraction of the EM.",
            "///",
            "/// - Space (`' '`) and tab (`'\\t'`): `0.5`",
            "/// - Printable ASCII (`U+0020..=U+007E`) and measured punctuation/symbols: table EM",
            "/// - Hangul / Hanja / full-width glyphs (`crate::is_full_width`): `1.0`",
            "/// - Everything else: `0.5`",
            "pub fn approx_advance_em(ch: char) -> f64 {",
            "    if ch == ' ' || ch == '\\t' {",
            "        return 0.5;",
            "    }",
            "    let cp = ch as u32;",
            "    if (0x20..=0x7E).contains(&cp) {",
            "        return ASCII_ADVANCE_EM[(cp - 0x20) as usize];",
            "    }",
            "    match ch {",
        ]
    )

    for cp, entry in extra_entries:
        em_str = format_em(entry["em"])
        comment = format_comment(cp, entry)
        lines.append("        '\\u{{{:04X}}}' => {}, // {}".format(cp, em_str, comment))

    lines.extend(
        [
            "        _ if crate::is_full_width(ch) => 1.0,",
            "        _ => 0.5,",
            "    }",
            "}",
            "",
        ]
    )

    return "\n".join(lines)


def main(argv=None):
    repo_root = Path(__file__).resolve().parent.parent
    default_out = repo_root / "crates" / "hwp-typeset" / "src" / "advance_table.rs"

    parser = argparse.ArgumentParser(
        description="Generate crates/hwp-typeset/src/advance_table.rs from advance-table.json."
    )
    parser.add_argument("input_json", type=Path, help="Path to advance-table.json")
    parser.add_argument(
        "-o",
        "--output",
        type=Path,
        default=default_out,
        help="Output Rust file path (default: %(default)s; use '-' for stdout)",
    )
    args = parser.parse_args(argv)

    with args.input_json.open("r", encoding="utf-8") as fh:
        data = json.load(fh)

    rendered = generate_rust(data)

    if str(args.output) == "-":
        sys.stdout.write(rendered)
    else:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        with args.output.open("w", encoding="utf-8", newline="\n") as fh:
            fh.write(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
