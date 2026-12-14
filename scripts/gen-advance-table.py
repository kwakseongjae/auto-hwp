#!/usr/bin/env python3
"""Generate crates/hwp-typeset/src/advance_table.rs from advance-table.json and a bundled TTF.

Usage:
    python3 scripts/gen-advance-table.py <path/to/advance-table.json> \
        [--font assets/fonts/NanumGothic-Regular.ttf] \
        [-o <output.rs>] \
        [--report <ratio-report.md>]

Only uses the Python standard library and produces deterministic output for a given input.
"""

import argparse
import json
from pathlib import Path
import statistics
import struct
import sys


ASCII_START = 0x20
ASCII_END = 0x7E
DEFAULT_FALLBACK_EM = 0.5
MIN_UNGATED_SAMPLES = 30
DEFAULT_FONT_REL = Path("assets/fonts/NanumGothic-Regular.ttf")

# Hand-recorded Hancom measurements for glyphs that advance-table.json lacks (or holds only as a thin
# ungated sample, n < MIN_UNGATED_SAMPLES) and that `is_full_width` would otherwise put at 1.0 EM.
# cp → (em, n, how). Measured 2026-12-14 from the same Hancom-produced PDF set (27 readable PDFs):
# the PDF advance (`width / font size`) of every one-glyph text item, median over all faces. A
# measured entry in the input JSON still wins over these. Tagged `[measured]` in the output.
MEASURED_SUPPLEMENT = {
    # 【 】 (both glyphs together) — 맑은 고딕 0.508 (n=23) · 함초롬바탕 0.500 (n=8) · HY헤드라인M 1.000 (n=6). Taking them as
    # full-width wrapped a full Hancom line of the common "【…】" guidance text (#610 regression).
    0x3010: (0.508, 20, "single-glyph PDF advance, median over faces"),
    0x3011: (0.508, 17, "single-glyph PDF advance, median over faces"),
    # 고정폭 빈칸 — Hancom gives it about a quarter EM in every face measured (HWPX 8 docs n=130 · .hwp 5 docs
    # n=44, both median 0.239; gap between its neighbours in the Hancom PDF). The HWPX reader lifts
    # `<hp:fwSpace/>` to U+3000 and the .hwp reader lifts the same control to U+2007, so both carry
    # it; a literal U+3000 typed into text is rare (2 of the 55 .hwpx corpus documents, 23 chars). At 1.0 EM it wrapped a
    # Hancom one-line table-of-contents cell and added a page.
    0x2007: (0.239, 44, "gap between neighbours in Hancom PDFs (.hwp)"),
    0x3000: (0.239, 130, "gap between neighbours in Hancom PDFs (HWPX fwSpace)"),
}

# Non-ASCII, non-full-width punctuation/symbols to include in the table when not
# already present in advance-table.json.
EXTRA_PUNCTUATION = (
    0x00A7,  # § SECTION SIGN
    0x00AB,  # « LEFT-POINTING DOUBLE ANGLE QUOTATION MARK
    0x00B0,  # ° DEGREE SIGN
    0x00B1,  # ± PLUS-MINUS SIGN
    0x00BB,  # » RIGHT-POINTING DOUBLE ANGLE QUOTATION MARK
    0x00D7,  # × MULTIPLICATION SIGN
    0x00F7,  # ÷ DIVISION SIGN
    0x2010,  # ‐ HYPHEN
    0x2013,  # – EN DASH
    0x2014,  # — EM DASH
    0x2015,  # ― HORIZONTAL BAR
    0x201A,  # ‚ SINGLE LOW-9 QUOTATION MARK
    0x201C,  # “ LEFT DOUBLE QUOTATION MARK
    0x201D,  # ” RIGHT DOUBLE QUOTATION MARK
    0x201E,  # „ DOUBLE LOW-9 QUOTATION MARK
    0x2020,  # † DAGGER
    0x2021,  # ‡ DOUBLE DAGGER
    0x2025,  # ‥ TWO DOT LEADER
    0x2026,  # … HORIZONTAL ELLIPSIS
    0x2030,  # ‰ PER MILLE SIGN
    0x2032,  # ′ PRIME
    0x2033,  # ″ DOUBLE PRIME
    0x2039,  # ‹ SINGLE LEFT-POINTING ANGLE QUOTATION MARK
    0x203A,  # › SINGLE RIGHT-POINTING ANGLE QUOTATION MARK
    0x203B,  # ※ REFERENCE MARK
)


class TtfAdvanceReader:
    """Minimal stdlib-only TrueType/OpenType cmap (format 4/12) + hmtx reader."""

    def __init__(self, font_path: Path):
        self.font_path = font_path
        self.data = font_path.read_bytes()
        self.tables = self._parse_tables(self.data)

        head_off = self.tables["head"][0]
        self.units_per_em = struct.unpack(">H", self.data[head_off + 18 : head_off + 20])[0]
        if self.units_per_em == 0:
            raise ValueError("font head.unitsPerEm is 0")

        hhea_off = self.tables["hhea"][0]
        self.num_hmetrics = struct.unpack(">H", self.data[hhea_off + 34 : hhea_off + 36])[0]
        if self.num_hmetrics == 0:
            raise ValueError("font hhea.numberOfHMetrics is 0")

        self.hmtx_off = self.tables["hmtx"][0]
        self._cmap_fmt, self._cmap_parsed = self._parse_best_cmap()

    @staticmethod
    def _parse_tables(data: bytes) -> dict:
        num_tables = struct.unpack(">H", data[4:6])[0]
        tables = {}
        for i in range(num_tables):
            tag, _checksum, offset, length = struct.unpack(
                ">4sIII", data[12 + 16 * i : 28 + 16 * i]
            )
            tables[tag.decode("latin1")] = (offset, length)
        for required in ("head", "hhea", "hmtx", "cmap"):
            if required not in tables:
                raise ValueError("font missing required table '{}'".format(required))
        return tables

    def _parse_best_cmap(self):
        cmap_off = self.tables["cmap"][0]
        num_subtables = struct.unpack(">H", self.data[cmap_off + 2 : cmap_off + 4])[0]
        best = None
        for i in range(num_subtables):
            pid, eid, rel_off = struct.unpack(
                ">HHI", self.data[cmap_off + 4 + 8 * i : cmap_off + 12 + 8 * i]
            )
            sub_off = cmap_off + rel_off
            fmt = struct.unpack(">H", self.data[sub_off : sub_off + 2])[0]
            if fmt == 12 and ((pid == 3 and eid == 10) or pid == 0):
                best = (sub_off, 12)
                if pid == 3 and eid == 10:
                    break
            elif fmt == 4 and ((pid == 3 and eid in (1, 10)) or pid == 0):
                if best is None or best[1] != 12:
                    best = (sub_off, 4)
        if best is None:
            raise ValueError("font has no supported Unicode cmap (format 4 or 12)")

        sub_off, fmt = best
        if fmt == 12:
            n_groups = struct.unpack(">I", self.data[sub_off + 12 : sub_off + 16])[0]
            groups = []
            base = sub_off + 16
            for g in range(n_groups):
                start, end, start_gid = struct.unpack(
                    ">III", self.data[base + 12 * g : base + 12 * g + 12]
                )
                groups.append((start, end, start_gid))
            return (12, groups)

        seg_x2 = struct.unpack(">H", self.data[sub_off + 6 : sub_off + 8])[0]
        seg = seg_x2 // 2
        ends = struct.unpack(">{}H".format(seg), self.data[sub_off + 14 : sub_off + 14 + seg_x2])
        st_off = sub_off + 16 + seg_x2
        starts = struct.unpack(">{}H".format(seg), self.data[st_off : st_off + seg_x2])
        dl_off = st_off + seg_x2
        deltas = struct.unpack(">{}h".format(seg), self.data[dl_off : dl_off + seg_x2])
        ro_off = dl_off + seg_x2
        ros = struct.unpack(">{}H".format(seg), self.data[ro_off : ro_off + seg_x2])
        return (4, (seg, starts, ends, deltas, ros, ro_off))

    def glyph_id(self, cp: int) -> int:
        if self._cmap_fmt == 12:
            for start, end, start_gid in self._cmap_parsed:
                if start <= cp <= end:
                    return start_gid + (cp - start)
                if cp < start:
                    break
            return 0

        if cp > 0xFFFF:
            return 0
        seg, starts, ends, deltas, ros, ro_off = self._cmap_parsed
        for i in range(seg):
            if starts[i] <= cp <= ends[i]:
                if starts[i] == 0xFFFF and ends[i] == 0xFFFF:
                    return 0
                if ros[i] == 0:
                    return (cp + deltas[i]) & 0xFFFF
                ptr = ro_off + 2 * i + ros[i] + 2 * (cp - starts[i])
                raw_gid = struct.unpack(">H", self.data[ptr : ptr + 2])[0]
                return ((raw_gid + deltas[i]) & 0xFFFF) if raw_gid else 0
            if cp < starts[i]:
                break
        return 0

    def advance_em(self, cp: int):
        """Return advance width in EM (unrounded float), or None if glyph is missing."""
        gid = self.glyph_id(cp)
        if gid == 0:
            return None
        idx = min(gid, self.num_hmetrics - 1)
        adv_units = struct.unpack(
            ">H", self.data[self.hmtx_off + 4 * idx : self.hmtx_off + 4 * idx + 2]
        )[0]
        return adv_units / self.units_per_em


def is_full_width(cp: int) -> bool:
    """Mirror crates/hwp-typeset/src/lib.rs::is_full_width."""
    return (
        0x1100 <= cp <= 0x11FF
        or 0x2E80 <= cp <= 0x2FDF
        or 0x3000 <= cp <= 0x303F
        or 0x3040 <= cp <= 0x30FF
        or 0x3130 <= cp <= 0x318F
        or 0x3400 <= cp <= 0x4DBF
        or 0x4E00 <= cp <= 0x9FFF
        or 0xA960 <= cp <= 0xA97F
        or 0xAC00 <= cp <= 0xD7A3
        or 0xD7B0 <= cp <= 0xD7FF
        or 0xF900 <= cp <= 0xFAFF
        or 0xFF00 <= cp <= 0xFFEF
    )


def parse_codepoint(key: str):
    token = key.split()[0] if key else ""
    if not token.startswith("U+"):
        return None
    hex_part = token[2:]
    if not hex_part:
        return None
    try:
        return int(hex_part, 16)
    except ValueError:
        return None


def char_class(cp: int) -> str:
    if cp == 0x20:
        return "space"
    if 0x30 <= cp <= 0x39:
        return "digit"
    if 0x41 <= cp <= 0x5A:
        return "upper"
    if 0x61 <= cp <= 0x7A:
        return "lower"
    if 0x21 <= cp <= 0x7E:
        return "asciipunct"
    return "otherpunct"


def is_measured_entry(entry: dict) -> bool:
    if not isinstance(entry, dict) or "em" not in entry:
        return False
    filled = entry.get("filled")
    if not filled:
        return True
    if isinstance(filled, str) and filled.startswith("ungated"):
        return int(entry.get("n", 0)) >= MIN_UNGATED_SAMPLES
    return False


def format_em(value: float) -> str:
    return "{:.3f}".format(round(float(value), 3))


def format_char_label(cp: int) -> str:
    ch = chr(cp)
    if ch == "\\":
        return "'\\\\'"
    if ch == "'":
        return "'\\''"
    return "'{}'".format(ch)


def format_md_char(cp: int) -> str:
    ch = chr(cp)
    if ch == " ":
        return "`' '` (space)"
    if ch == "|":
        return "`\\|`"
    if ch == "`":
        return "`` ` ``"
    if ch == "\\":
        return "`\\`"
    return "`{}`".format(ch)


def format_measured_date(raw_date: str) -> str:
    if raw_date == "2026-12-08":
        return "2026-12-07/08"
    return raw_date or "unknown"


def extract_class_defaults(default_table: dict) -> dict:
    """Extract class medians from JSON `filled: class:<name>` entries (fallback for missing glyphs)."""
    class_medians = {}
    measured_by_class = {}
    for key, entry in default_table.items():
        cp = parse_codepoint(key)
        if cp is None or not isinstance(entry, dict) or "em" not in entry:
            continue
        filled = entry.get("filled")
        if isinstance(filled, str) and filled.startswith("class:"):
            cls_name = filled.split(":", 1)[1]
            class_medians.setdefault(cls_name, round(float(entry["em"]), 3))
        elif is_measured_entry(entry):
            measured_by_class.setdefault(char_class(cp), []).append(float(entry["em"]))

    for cls_name, vals in measured_by_class.items():
        if cls_name not in class_medians and vals:
            class_medians[cls_name] = round(statistics.median(vals), 3)
    return class_medians


def resolve_table(data: dict, font_reader: TtfAdvanceReader):
    """Resolve advance widths and tags for all table characters.

    Returns:
        ascii_rows: list of dicts for U+0020..=U+007E
        extra_rows: sorted list of dicts for non-ASCII table entries
    """
    default_table = data.get("default")
    if not isinstance(default_table, dict):
        raise ValueError("input JSON must contain a 'default' object")

    json_entries = {}
    for key, entry in default_table.items():
        cp = parse_codepoint(key)
        if cp is None:
            continue
        if not isinstance(entry, dict) or "em" not in entry:
            raise ValueError("entry {} is missing 'em'".format(key))
        json_entries[cp] = entry

    # Hand-recorded Hancom measurements fill only glyphs the input does not already measure.
    for cp, (em, n, _how) in MEASURED_SUPPLEMENT.items():
        if not is_measured_entry(json_entries.get(cp)):
            json_entries[cp] = {"em": em, "n": n, "supplement": True}

    class_defaults = extract_class_defaults(default_table)

    def resolve_cp(cp: int) -> dict:
        entry = json_entries.get(cp)
        font_raw = font_reader.advance_em(cp)
        font_em = round(font_raw, 3) if font_raw is not None else None
        cls_name = char_class(cp)

        if cp == 0x20:
            tag = "measured" if (entry is not None and is_measured_entry(entry)) else "class-default"
            return {
                "cp": cp,
                "em": 0.500,
                "tag": tag,
                "class": cls_name,
                "measured_em": 0.500 if tag == "measured" else None,
                "font_em": font_em,
                "json_entry": entry,
            }

        if entry is not None and is_measured_entry(entry):
            em = round(float(entry["em"]), 3)
            return {
                "cp": cp,
                "em": em,
                "tag": "measured",
                "class": cls_name,
                "measured_em": em,
                "font_em": font_em,
                "json_entry": entry,
            }

        if font_em is not None:
            return {
                "cp": cp,
                "em": font_em,
                "tag": "bundled-font",
                "class": cls_name,
                "measured_em": None,
                "font_em": font_em,
                "json_entry": entry,
            }

        if entry is not None and "em" in entry:
            fallback_em = round(float(entry["em"]), 3)
        elif cls_name in ("upper", "lower", "digit", "asciipunct") and cls_name in class_defaults:
            fallback_em = class_defaults[cls_name]
        else:
            fallback_em = DEFAULT_FALLBACK_EM

        return {
            "cp": cp,
            "em": fallback_em,
            "tag": "class-default",
            "class": cls_name,
            "measured_em": None,
            "font_em": None,
            "json_entry": entry,
        }

    ascii_rows = [resolve_cp(cp) for cp in range(ASCII_START, ASCII_END + 1)]

    extra_cps = set()
    for cp, entry in json_entries.items():
        if ASCII_START <= cp <= ASCII_END:
            continue
        if is_measured_entry(entry):
            extra_cps.add(cp)
        elif not is_full_width(cp):
            extra_cps.add(cp)

    for cp in EXTRA_PUNCTUATION:
        if not (ASCII_START <= cp <= ASCII_END) and not is_full_width(cp):
            extra_cps.add(cp)

    extra_rows = [resolve_cp(cp) for cp in sorted(extra_cps)]
    return ascii_rows, extra_rows


def generate_rust(data: dict, ascii_rows: list, extra_rows: list, font_label: str) -> str:
    pairs = data.get("pairs", 0)
    measured_date = format_measured_date(str(data.get("measuredAt", "")))

    all_rows = ascii_rows + extra_rows
    tag_counts = {"measured": 0, "bundled-font": 0, "class-default": 0}
    for row in all_rows:
        tag_counts[row["tag"]] += 1

    lines = [
        "//! 근사 글자 전진 폭 표(em 단위).",
        "//!",
        "//! 출처: 한컴이 만든 PDF 실측 · {}쌍 · 측정일 {} · 번들 글꼴 `{}`.".format(
            pairs, measured_date, font_label
        ),
        "//! 생성: `scripts/gen-advance-table.py` (손으로 고치지 말 것).",
    ]
    # Only the glyphs the supplement actually filled (an input JSON that already measures one keeps its own).
    supplemented = sorted(
        row["cp"]
        for row in all_rows
        if row["json_entry"] is not None and row["json_entry"].get("supplement")
    )
    if supplemented:
        lines.append(
            "//! 보충 실측(생성기의 `MEASURED_SUPPLEMENT` · 입력 JSON 에 실측이 없는 글자): {}.".format(
                " · ".join("U+{:04X}".format(cp) for cp in supplemented)
            )
        )
    lines += [
        "//! 채움 규칙: [measured] 한컴 실측(직접 또는 ungated n>=30) → [bundled-font] 번들 글꼴 hmtx/unitsPerEm → [class-default] 종류 기본값.",
        "//! 글자 수: 총 {}자 (measured {} · bundled-font {} · class-default {}).".format(
            len(all_rows),
            tag_counts["measured"],
            tag_counts["bundled-font"],
            tag_counts["class-default"],
        ),
        "",
        "/// Printable ASCII (`U+0020..=U+007E`) advance widths as fractions of the EM.",
        "const ASCII_ADVANCE_EM: [f64; {}] = [".format(ASCII_END - ASCII_START + 1),
    ]

    for row in ascii_rows:
        cp = row["cp"]
        lines.append(
            "    {}, // U+{:04X} {} [{}]".format(
                format_em(row["em"]), cp, format_char_label(cp), row["tag"]
            )
        )

    lines.extend(
        [
            "];",
            "",
            "/// Approximate advance width as a fraction of the EM.",
            "///",
            "/// - Space (`' '`) and tab (`'\\t'`): `0.5`",
            "/// - Printable ASCII (`U+0020..=U+007E`) and listed punctuation/symbols: table EM",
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

    for row in extra_rows:
        cp = row["cp"]
        lines.append(
            "        '\\u{{{:04X}}}' => {}, // U+{:04X} {} [{}]".format(
                cp, format_em(row["em"]), cp, format_char_label(cp), row["tag"]
            )
        )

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


def parse_measured_extra(data: dict) -> dict:
    """Parse `measuredExtra.chars` keyed by codepoint (verification only, never put into table)."""
    extra_map = {}
    me = data.get("measuredExtra")
    if not isinstance(me, dict):
        return extra_map
    chars = me.get("chars")
    if not isinstance(chars, dict):
        return extra_map
    for key, val in chars.items():
        cp = parse_codepoint(key)
        if cp is not None and isinstance(val, dict):
            extra_map[cp] = val
    return extra_map


def format_extra_cell(extra_info) -> str:
    if not extra_info:
        return "-"
    ug = extra_info.get("ungated")
    gt = extra_info.get("gated")
    if isinstance(ug, dict) and "em" in ug:
        parts = ["{:.3f} (n={})".format(float(ug["em"]), int(ug.get("n", 0)))]
        if isinstance(gt, dict) and "em" in gt:
            parts.append("gated {:.3f} (n={})".format(float(gt["em"]), int(gt.get("n", 0))))
        return ", ".join(parts)
    if isinstance(gt, dict) and "em" in gt:
        return "gated {:.3f} (n={})".format(float(gt["em"]), int(gt.get("n", 0)))
    return "없음"


def summarize_ratios(ratios: list) -> tuple:
    if not ratios:
        return (0, "-", "-", "-", "0 / 0 (0.0%)")
    med = statistics.median(ratios)
    mn = min(ratios)
    mx = max(ratios)
    within = sum(1 for r in ratios if 0.95 <= r <= 1.05)
    pct = 100.0 * within / len(ratios)
    return (
        len(ratios),
        "{:.3f}".format(med),
        "{:.3f}".format(mn),
        "{:.3f}".format(mx),
        "{} / {} ({:.1f}%)".format(within, len(ratios), pct),
    )


def generate_report(
    data: dict,
    ascii_rows: list,
    extra_rows: list,
    font_reader: TtfAdvanceReader,
    font_label: str,
) -> str:
    all_rows = ascii_rows + extra_rows
    extra_map = parse_measured_extra(data)

    tag_counts = {"measured": 0, "bundled-font": 0, "class-default": 0}
    for row in all_rows:
        tag_counts[row["tag"]] += 1

    both_rows = []
    for row in all_rows:
        if row["measured_em"] is not None and row["font_em"] is not None and row["font_em"] > 0:
            ratio = row["measured_em"] / row["font_em"]
            both_rows.append((row, ratio))

    class_order = ["space", "digit", "upper", "lower", "asciipunct", "otherpunct"]
    class_labels = {
        "space": "공백 (`space`)",
        "digit": "숫자 (`digit`)",
        "upper": "영문 대문자 (`upper`)",
        "lower": "영문 소문자 (`lower`)",
        "asciipunct": "ASCII 문장부호 (`asciipunct`)",
        "otherpunct": "비-ASCII 문장부호 (`otherpunct`)",
    }

    lines = [
        "# 실측 ÷ 번들 글꼴 전진 폭 비 보고서",
        "",
        "- 번들 글꼴: `{}` (`unitsPerEm = {}`, `numberOfHMetrics = {}`)".format(
            font_label, font_reader.units_per_em, font_reader.num_hmetrics
        ),
        "- 실측 입력: 한컴 PDF {}쌍 (측정일 {})".format(
            data.get("pairs", 0), format_measured_date(str(data.get("measuredAt", "")))
        ),
        "- 표 글자 수: 총 **{}자** (`measured` {} · `bundled-font` {} · `class-default` {})".format(
            len(all_rows),
            tag_counts["measured"],
            tag_counts["bundled-font"],
            tag_counts["class-default"],
        ),
        "- 둘 다 있는 글자(실측 `measured` ∩ 번들 글꼴 글리프 존재): **{}자**".format(
            len(both_rows)
        ),
        "",
        "## 1. 종류별 비(실측 ÷ 번들) 요약",
        "",
        "| 종류 | 글자 수 | 중앙값 | 최소 | 최대 | 1.0 ± 0.05 안 |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ]

    for cls_name in class_order:
        cls_ratios = [r for row, r in both_rows if row["class"] == cls_name]
        if not cls_ratios:
            continue
        cnt, med, mn, mx, within_str = summarize_ratios(cls_ratios)
        lines.append(
            "| {} | {} | {} | {} | {} | {} |".format(
                class_labels[cls_name], cnt, med, mn, mx, within_str
            )
        )

    all_ratios = [r for _, r in both_rows]
    non_space_ratios = [r for row, r in both_rows if row["class"] != "space"]
    cnt, med, mn, mx, within_str = summarize_ratios(non_space_ratios)
    lines.append(
        "| **전체 (공백 제외)** | **{}** | **{}** | **{}** | **{}** | **{}** |".format(
            cnt, med, mn, mx, within_str
        )
    )
    cnt, med, mn, mx, within_str = summarize_ratios(all_ratios)
    lines.append(
        "| **전체 (공백 포함)** | **{}** | **{}** | **{}** | **{}** | **{}** |".format(
            cnt, med, mn, mx, within_str
        )
    )

    lines.extend(
        [
            "",
            "## 2. 둘 다 있는 글자 표 (실측 ÷ 번들 글꼴)",
            "",
            "| 글자 | 코드포인트 | 종류 | 실측 (em) | 번들 (em) | 비 (실측/번들) | 1.0±0.05 | `measuredExtra` (검증용) |",
            "| --- | --- | --- | ---: | ---: | ---: | :---: | --- |",
        ]
    )

    for row, ratio in both_rows:
        cp = row["cp"]
        in_band = "O" if (0.95 <= ratio <= 1.05) else ""
        extra_str = format_extra_cell(extra_map.get(cp))
        lines.append(
            "| {} | U+{:04X} | `{}` | {:.3f} | {:.3f} | {:.3f} | {} | {} |".format(
                format_md_char(cp),
                cp,
                row["class"],
                row["measured_em"],
                row["font_em"],
                ratio,
                in_band,
                extra_str,
            )
        )

    # Verification section: bundled-font entries compared against measuredExtra (not put into table)
    verify_rows = []
    for row in all_rows:
        if row["tag"] != "bundled-font":
            continue
        cp = row["cp"]
        extra_info = extra_map.get(cp)
        if not extra_info:
            continue
        ug = extra_info.get("ungated")
        ug_em = float(ug["em"]) if (isinstance(ug, dict) and "em" in ug) else None
        ug_n = int(ug.get("n", 0)) if isinstance(ug, dict) else 0
        ratio = (ug_em / row["font_em"]) if (ug_em is not None and row["font_em"] > 0) else None
        old_entry = row["json_entry"]
        old_str = (
            "{:.3f} ({})".format(float(old_entry["em"]), old_entry.get("filled", ""))
            if old_entry
            else "표에 없음 (0.500)"
        )
        verify_rows.append((row, ug_em, ug_n, ratio, extra_info, old_str))

    lines.extend(
        [
            "",
            "## 3. `bundled-font` 채움 글자 검증 (대조: `measuredExtra`, 표에는 미반영)",
            "",
            "`measuredExtra` 의 추가 측정값(표본이 얇아 표에는 넣지 않음)과 `bundled-font` 채움값 비교예요.",
            "",
        ]
    )

    valid_verify_ratios = [r for _, _, _, r, _, _ in verify_rows if r is not None]
    if valid_verify_ratios:
        lines.extend(
            [
                "| 종류 | 비교 글자 수 | 중앙값 (extra/번들) | 최소 | 최대 | 1.0 ± 0.05 안 |",
                "| --- | ---: | ---: | ---: | ---: | ---: |",
            ]
        )
        for cls_name in class_order:
            cls_ratios = [r for row, _, _, r, _, _ in verify_rows if r is not None and row["class"] == cls_name]
            if not cls_ratios:
                continue
            cnt, med, mn, mx, within_str = summarize_ratios(cls_ratios)
            lines.append(
                "| {} | {} | {} | {} | {} | {} |".format(
                    class_labels[cls_name], cnt, med, mn, mx, within_str
                )
            )
        cnt, med, mn, mx, within_str = summarize_ratios(valid_verify_ratios)
        lines.append(
            "| **검증 합계** | **{}** | **{}** | **{}** | **{}** | **{}** |".format(
                cnt, med, mn, mx, within_str
            )
        )
        lines.append("")

    lines.extend(
        [
            "| 글자 | 코드포인트 | 종류 | 번들 채택 (em) | `measuredExtra` (검증용) | 비 (extra/번들) | 기존 표 |",
            "| --- | --- | --- | ---: | --- | ---: | --- |",
        ]
    )

    for row, ug_em, ug_n, ratio, extra_info, old_str in verify_rows:
        cp = row["cp"]
        ratio_str = "{:.3f}".format(ratio) if ratio is not None else "-"
        lines.append(
            "| {} | U+{:04X} | `{}` | {:.3f} | {} | {} | {} |".format(
                format_md_char(cp),
                cp,
                row["class"],
                row["font_em"],
                format_extra_cell(extra_info),
                ratio_str,
                old_str,
            )
        )

    lines.append("")
    return "\n".join(lines)


def resolve_font_path(font_arg: Path, repo_root: Path) -> tuple:
    """Resolve font path against CWD first, then repo root; return (actual_path, display_label)."""
    if font_arg.is_file():
        resolved = font_arg
    else:
        candidate = repo_root / font_arg
        if candidate.is_file():
            resolved = candidate
        else:
            raise FileNotFoundError("font file not found: {}".format(font_arg))
    try:
        label = resolved.resolve().relative_to(repo_root.resolve()).as_posix()
    except ValueError:
        label = font_arg.as_posix()
    return resolved, label


def main(argv=None):
    repo_root = Path(__file__).resolve().parent.parent
    default_out = repo_root / "crates" / "hwp-typeset" / "src" / "advance_table.rs"

    parser = argparse.ArgumentParser(
        description="Generate crates/hwp-typeset/src/advance_table.rs from advance-table.json and a bundled TTF."
    )
    parser.add_argument("input_json", type=Path, help="Path to advance-table.json")
    parser.add_argument(
        "--font",
        type=Path,
        default=DEFAULT_FONT_REL,
        help="Path to bundled TTF font (default: assets/fonts/NanumGothic-Regular.ttf)",
    )
    parser.add_argument(
        "-o",
        "--output",
        type=Path,
        default=default_out,
        help="Output Rust file path (default: %(default)s; use '-' for stdout)",
    )
    parser.add_argument(
        "--report",
        type=Path,
        default=None,
        help="Optional output path for markdown measured-vs-bundled ratio report",
    )
    args = parser.parse_args(argv)

    with args.input_json.open("r", encoding="utf-8") as fh:
        data = json.load(fh)

    font_path, font_label = resolve_font_path(args.font, repo_root)
    font_reader = TtfAdvanceReader(font_path)

    ascii_rows, extra_rows = resolve_table(data, font_reader)
    rendered = generate_rust(data, ascii_rows, extra_rows, font_label)

    if str(args.output) == "-":
        sys.stdout.write(rendered)
    else:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        with args.output.open("w", encoding="utf-8", newline="\n") as fh:
            fh.write(rendered)

    if args.report is not None:
        report_md = generate_report(data, ascii_rows, extra_rows, font_reader, font_label)
        args.report.parent.mkdir(parents=True, exist_ok=True)
        with args.report.open("w", encoding="utf-8", newline="\n") as fh:
            fh.write(report_md)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
