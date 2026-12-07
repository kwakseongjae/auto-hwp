#!/usr/bin/env python3
"""Line-end parity metric (report-only): compare line-break positions between reference and candidate PDFs.

    python3 scripts/hancom-parity/line-ends.py --pairs PAIRS.json --out SWEEP_OUT \
        --report REPORT.md [--json REPORT.json] [--labels A,B]

Reads `OUT/<label>/cand.pdf` (candidate) and each pair's `reference` PDF from `--pairs`
(schema_version 1), extracts lines with `pdftotext -bbox-layout`, aligns the two character
streams via `difflib.SequenceMatcher(..., autojunk=False)`, and classifies every reference
line break as exact (`d == 0`), early (`d < 0`), late (`d > 0`), or unpaired (`|d| > 30` or
unmapped).

Standard library only; requires Poppler `pdftotext` on PATH.  Report-only (exits non-zero only
for tool or input errors).
"""

from __future__ import annotations

import argparse
import bisect
import difflib
import json
import os
import re
import shutil
import subprocess
import sys
import time
import unicodedata
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Sequence

PAIR_FIELDS = {"label", "group", "source", "reference", "note", "page_comparable"}
MAX_DISTANCE = 30  # character offset ceiling; larger offsets are counted as unpaired

_XML_ILLEGAL_CTRL = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f]")
_RE_PAGE = re.compile(r"<page\b[^>]*>")
_RE_LINE = re.compile(r"<line\b[^>]*>")
_RE_WORD = re.compile(r"<word\b[^>]*>(.*?)</word>")


# ---------------------------------------------------------------------------------------------
# pure functions (unit-tested without Poppler)


def _is_key_char(ch: str) -> bool:
    cp = ord(ch)
    if 0xAC00 <= cp <= 0xD7A3:  # Hangul syllables
        return True
    if (
        0x3400 <= cp <= 0x4DBF  # CJK Unified Ideographs Extension A
        or 0x4E00 <= cp <= 0x9FFF  # CJK Unified Ideographs
        or 0xF900 <= cp <= 0xFAFF  # CJK Compatibility Ideographs
        or 0x20000 <= cp <= 0x2CEAF  # CJK Unified Ideographs Extensions B-E
    ):
        return True
    if 0x30 <= cp <= 0x39:  # ASCII digits
        return True
    if 0x41 <= cp <= 0x5A or 0x61 <= cp <= 0x7A:  # ASCII Latin letters
        return True
    if 0x00C0 <= cp <= 0x024F and ch.isalpha():  # Extended Latin letters
        return True
    return False


def line_key(text: str) -> str:
    """Keep only Hangul syllables, CJK ideographs, digits, and Latin letters (NFKC-normalized)."""
    normalized = unicodedata.normalize("NFKC", text)
    return "".join(ch for ch in normalized if _is_key_char(ch))


def _unescape_xml(text: str) -> str:
    return (
        text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", '"')
        .replace("&apos;", "'")
        .replace("&amp;", "&")
    )


def _local_tag(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def parse_bbox_layout_lines(xhtml: str) -> list[str]:
    """Parse `pdftotext -bbox-layout` XML into non-empty line keys in page->flow->block->line order."""
    cleaned = _XML_ILLEGAL_CTRL.sub("", xhtml)
    try:
        root = ET.fromstring(cleaned)
    except ET.ParseError:
        return _parse_bbox_layout_fallback(cleaned)

    keys: list[str] = []
    # Document-order traversal visits <page> -> <flow> -> <block> -> <line> -> <word>.
    for elem in root.iter():
        if _local_tag(elem.tag) != "line":
            continue
        words = [
            "".join(word.itertext())
            for word in elem.iter()
            if _local_tag(word.tag) == "word"
        ]
        key = line_key(" ".join(words))
        if key:
            keys.append(key)
    return keys


def _parse_bbox_layout_fallback(xhtml: str) -> list[str]:
    """Regex fallback if a PDF emits malformed XML around `pdftotext -bbox-layout`."""
    keys: list[str] = []
    in_page = False
    words: list[str] | None = None

    def flush() -> None:
        nonlocal words
        if words is not None:
            key = line_key(" ".join(words))
            if key:
                keys.append(key)
            words = None

    for raw in xhtml.splitlines():
        if _RE_PAGE.search(raw):
            flush()
            in_page = True
            continue
        if _RE_LINE.search(raw) and in_page:
            flush()
            words = []
            continue
        if words is not None:
            found = _RE_WORD.findall(raw)
            if found:
                words.extend(_unescape_xml(w) for w in found)
            if "</line>" in raw:
                flush()
    flush()
    return keys


def build_stream(lines: Sequence[str], *, normalize: bool = True) -> tuple[str, list[int]]:
    """Concatenate non-empty line keys into a character stream and record line-end offsets.

    The final line's end is excluded because it is the end of the document, not a line break.
    """
    keys = [line_key(line) if normalize else line for line in lines]
    keys = [k for k in keys if k]
    stream = "".join(keys)
    ends: list[int] = []
    pos = 0
    for k in keys[:-1]:
        pos += len(k)
        ends.append(pos)
    return stream, ends


def nearest_line_end(cand_ends: Sequence[int], pos: int) -> int | None:
    """Return the element in sorted `cand_ends` closest to `pos` (ties break toward the smaller index)."""
    if not cand_ends:
        return None
    idx = bisect.bisect_left(cand_ends, pos)
    if idx == 0:
        return cand_ends[0]
    if idx == len(cand_ends):
        return cand_ends[-1]
    left = cand_ends[idx - 1]
    right = cand_ends[idx]
    return left if (pos - left) <= (right - pos) else right


def map_ref_ends_to_offsets(
    ref_stream: str,
    ref_ends: Sequence[int],
    cand_stream: str,
    cand_ends: Sequence[int],
    *,
    max_distance: int = MAX_DISTANCE,
) -> tuple[list[int | None], int]:
    """Align `ref_stream` and `cand_stream` and compute `d = o - m` for each reference line end.

    Returns `(offsets, matched_chars)` where each entry in `offsets` is `int` if paired within
    `max_distance` characters, or `None` if unmapped / too far.
    """
    if not ref_ends:
        matched = sum(
            b.size
            for b in difflib.SequenceMatcher(None, ref_stream, cand_stream, autojunk=False).get_matching_blocks()
        )
        return [], matched

    matcher = difflib.SequenceMatcher(None, ref_stream, cand_stream, autojunk=False)
    blocks = [b for b in matcher.get_matching_blocks() if b.size > 0]
    matched_chars = sum(b.size for b in blocks)

    offsets: list[int | None] = []
    bi = 0
    num_blocks = len(blocks)
    for h in ref_ends:
        while bi < num_blocks and blocks[bi].a + blocks[bi].size < h:
            bi += 1
        candidates_m: list[int] = []
        if bi < num_blocks:
            blk = blocks[bi]
            if blk.a <= h <= blk.a + blk.size:
                candidates_m.append(h + (blk.b - blk.a))
        if bi + 1 < num_blocks:
            nxt = blocks[bi + 1]
            if nxt.a == h:
                candidates_m.append(nxt.b)

        if not candidates_m or not cand_ends:
            offsets.append(None)
            continue

        best_d: int | None = None
        for m in candidates_m:
            o = nearest_line_end(cand_ends, m)
            if o is None:
                continue
            d = o - m
            if best_d is None or abs(d) < abs(best_d):
                best_d = d

        if best_d is None or abs(best_d) > max_distance:
            offsets.append(None)
        else:
            offsets.append(best_d)

    return offsets, matched_chars


def classify_offsets(offsets: Sequence[int | None]) -> dict:
    """Bucket line-end offsets into exact, early (1 / 2-3 / 4+), late (1 / 2-3 / 4+), and unpaired."""
    total = len(offsets)
    exact = 0
    early_1 = early_2_3 = early_4_plus = 0
    late_1 = late_2_3 = late_4_plus = 0
    unpaired = 0

    for d in offsets:
        if d is None:
            unpaired += 1
        elif d == 0:
            exact += 1
        elif d < 0:
            mag = -d
            if mag == 1:
                early_1 += 1
            elif mag <= 3:
                early_2_3 += 1
            else:
                early_4_plus += 1
        else:
            if d == 1:
                late_1 += 1
            elif d <= 3:
                late_2_3 += 1
            else:
                late_4_plus += 1

    early_total = early_1 + early_2_3 + early_4_plus
    late_total = late_1 + late_2_3 + late_4_plus
    paired = exact + early_total + late_total

    return {
        "ref_line_ends": total,
        "paired": paired,
        "unpaired": unpaired,
        "unpaired_rate": (unpaired / total) if total else None,
        "exact": exact,
        "exact_rate": (exact / paired) if paired else None,
        "early_total": early_total,
        "early_rate": (early_total / paired) if paired else None,
        "early_1": early_1,
        "early_2_3": early_2_3,
        "early_4_plus": early_4_plus,
        "late_total": late_total,
        "late_rate": (late_total / paired) if paired else None,
        "late_1": late_1,
        "late_2_3": late_2_3,
        "late_4_plus": late_4_plus,
    }


def compare_line_ends(
    ref_lines: Sequence[str],
    cand_lines: Sequence[str],
    *,
    normalize: bool = True,
    max_distance: int = MAX_DISTANCE,
) -> dict:
    """End-to-end pure comparison of reference and candidate line lists."""
    ref_stream, ref_ends = build_stream(ref_lines, normalize=normalize)
    cand_stream, cand_ends = build_stream(cand_lines, normalize=normalize)
    offsets, matched_chars = map_ref_ends_to_offsets(
        ref_stream, ref_ends, cand_stream, cand_ends, max_distance=max_distance
    )
    metrics = classify_offsets(offsets)
    metrics["ref_chars"] = len(ref_stream)
    metrics["cand_chars"] = len(cand_stream)
    metrics["cand_line_ends"] = len(cand_ends)
    metrics["matched_chars"] = matched_chars
    metrics["char_match_rate"] = (matched_chars / len(ref_stream)) if ref_stream else None
    return metrics


# ---------------------------------------------------------------------------------------------
# pairs & Poppler IO


def load_pairs(path: Path) -> list[dict]:
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or data.get("schema_version") != 1 or not isinstance(data.get("pairs"), list):
        raise ValueError("pairs file must be {schema_version: 1, pairs: [...]}")
    unknown_top = set(data) - {"schema_version", "pairs"}
    if unknown_top:
        raise ValueError(f"unknown top-level fields: {sorted(unknown_top)}")
    labels: set[str] = set()
    pairs: list[dict] = []
    for index, pair in enumerate(data["pairs"]):
        if not isinstance(pair, dict):
            raise ValueError(f"pair {index} is not an object")
        unknown = set(pair) - PAIR_FIELDS
        missing = {"label", "group", "source", "reference"} - set(pair)
        if unknown or missing:
            raise ValueError(f"pair {index}: unknown {sorted(unknown)} missing {sorted(missing)}")
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,40}", pair["label"]):
            raise ValueError(f"pair {index}: label must be a short [A-Za-z0-9_.-] name")
        if "page_comparable" in pair and not isinstance(pair["page_comparable"], bool):
            raise ValueError(f"pair {index}: page_comparable must be true/false")
        if pair["label"] in labels:
            raise ValueError(f"duplicate label {pair['label']}")
        labels.add(pair["label"])
        resolved = dict(pair)
        ref_path = Path(os.path.expanduser(pair["reference"]))
        if not ref_path.is_absolute():
            ref_path = (path.parent / ref_path).resolve()
        if not ref_path.is_file():
            raise ValueError(f"{pair['label']}: reference not found")
        resolved["reference"] = str(ref_path)
        pairs.append(resolved)
    return pairs


def extract_pdf_lines(pdf: Path, *, timeout: int = 300) -> tuple[object, list[str]]:
    try:
        proc = subprocess.run(
            ["pdftotext", "-bbox-layout", str(pdf), "-"],
            capture_output=True,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return "timeout", []
    if proc.returncode != 0:
        return proc.returncode, []
    return 0, parse_bbox_layout_lines(proc.stdout.decode("utf-8", "replace"))


def measure_pair(pair: dict, out_dir: Path) -> dict:
    started = time.monotonic()
    res: dict = {
        "label": pair["label"],
        "group": pair["group"],
        "page_comparable": pair.get("page_comparable", True),
    }
    cand_pdf = out_dir / pair["label"] / "cand.pdf"
    if not cand_pdf.is_file():
        res["status"] = "candidate_missing"
        res["seconds"] = round(time.monotonic() - started, 3)
        return res

    ref_rc, ref_lines = extract_pdf_lines(Path(pair["reference"]))
    if ref_rc != 0:
        res["status"] = "reference_unreadable"
        res["seconds"] = round(time.monotonic() - started, 3)
        return res

    cand_rc, cand_lines = extract_pdf_lines(cand_pdf)
    if cand_rc != 0:
        res["status"] = "candidate_unreadable"
        res["seconds"] = round(time.monotonic() - started, 3)
        return res

    if not ref_lines or not cand_lines:
        res["status"] = "no_extractable_text"
        res["seconds"] = round(time.monotonic() - started, 3)
        return res

    metrics = compare_line_ends(ref_lines, cand_lines, normalize=False)
    res["status"] = "ok"
    res["metrics"] = metrics
    res["seconds"] = round(time.monotonic() - started, 3)
    return res


# ---------------------------------------------------------------------------------------------
# report formatting


def _fmt_pct(value: float | None) -> str:
    return "–" if value is None else f"{100.0 * value:.1f}%"


def _fmt_int(value: int | None) -> str:
    return "–" if value is None else str(value)


def summarize(results: list[dict], *, elapsed_seconds: float | None = None) -> tuple[dict, str]:
    ok = [r for r in results if r.get("status") == "ok" and r.get("page_comparable", True)]
    excluded_not_comparable = sum(
        r.get("status") == "ok" and not r.get("page_comparable", True) for r in results
    )
    unreadable_or_missing = sum(r.get("status") != "ok" for r in results)

    sum_fields = (
        "ref_line_ends",
        "paired",
        "unpaired",
        "exact",
        "early_total",
        "early_1",
        "early_2_3",
        "early_4_plus",
        "late_total",
        "late_1",
        "late_2_3",
        "late_4_plus",
        "ref_chars",
        "cand_chars",
        "cand_line_ends",
        "matched_chars",
    )
    agg = {k: sum(r["metrics"][k] for r in ok) for k in sum_fields}
    total_ends = agg["ref_line_ends"]
    paired = agg["paired"]
    totals: dict = {
        "pairs": len(results),
        "comparable": len(ok),
        "excluded_not_page_comparable": excluded_not_comparable,
        "unreadable_or_missing": unreadable_or_missing,
        **agg,
        "unpaired_rate": (agg["unpaired"] / total_ends) if total_ends else None,
        "exact_rate": (agg["exact"] / paired) if paired else None,
        "early_rate": (agg["early_total"] / paired) if paired else None,
        "late_rate": (agg["late_total"] / paired) if paired else None,
        "char_match_rate": (agg["matched_chars"] / agg["ref_chars"]) if agg["ref_chars"] else None,
    }
    if elapsed_seconds is not None:
        totals["elapsed_seconds"] = round(elapsed_seconds, 2)

    lines = [
        "# 한컴 PDF 대비 줄 끝 위치 비교 (보고용)",
        "",
        f"- 대상 쌍: {totals['pairs']} · 합계 포함(page_comparable): {totals['comparable']} · "
        f"합계 제외(page_comparable=false): {totals['excluded_not_page_comparable']} · "
        f"읽기/누락 오류: {totals['unreadable_or_missing']}"
        + (f" · 실행 시간: {totals['elapsed_seconds']:.2f}s" if elapsed_seconds is not None else ""),
        "- 기준: 같은 자리 · 일찍 · 늦게 비율은 **짝 있는 줄 끝** 분모, 짝 없음 비율은 **전체 한컴 줄 끝** 분모 (`|d| > 30` 또는 미매핑 = 짝 없음).",
        "",
        "## 전체 합계",
        "",
        "| 한컴 줄 끝 | 짝 있음 | 짝 없음 (%) | 같은 자리 (%) | 일찍 합계 (%) | 일찍 1 / 2~3 / 4+ | 늦게 합계 (%) | 늦게 1 / 2~3 / 4+ | 문자 일치율 |",
        "|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
        (
            f"| {totals['ref_line_ends']} | {totals['paired']} | "
            f"{totals['unpaired']} ({_fmt_pct(totals['unpaired_rate'])}) | "
            f"{totals['exact']} ({_fmt_pct(totals['exact_rate'])}) | "
            f"{totals['early_total']} ({_fmt_pct(totals['early_rate'])}) | "
            f"{totals['early_1']} / {totals['early_2_3']} / {totals['early_4_plus']} | "
            f"{totals['late_total']} ({_fmt_pct(totals['late_rate'])}) | "
            f"{totals['late_1']} / {totals['late_2_3']} / {totals['late_4_plus']} | "
            f"{_fmt_pct(totals['char_match_rate'])} |"
        ),
        "",
        "## 문서별 결과",
        "",
        "| label | group | 상태 | 한컴 줄 끝 | 짝 있음 | 짝 없음 (%) | 같은 자리 (%) | 일찍 합계 (%) | 일찍 1 / 2~3 / 4+ | 늦게 합계 (%) | 늦게 1 / 2~3 / 4+ |",
        "|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]

    for r in results:
        if r.get("status") != "ok":
            lines.append(
                f"| {r['label']} | {r['group']} | {r['status']} | – | – | – | – | – | – | – | – |"
            )
            continue
        m = r["metrics"]
        status_note = "ok" if r.get("page_comparable", True) else "ok (합계 제외)"
        lines.append(
            f"| {r['label']} | {r['group']} | {status_note} | "
            f"{m['ref_line_ends']} | {m['paired']} | "
            f"{m['unpaired']} ({_fmt_pct(m['unpaired_rate'])}) | "
            f"{m['exact']} ({_fmt_pct(m['exact_rate'])}) | "
            f"{m['early_total']} ({_fmt_pct(m['early_rate'])}) | "
            f"{m['early_1']} / {m['early_2_3']} / {m['early_4_plus']} | "
            f"{m['late_total']} ({_fmt_pct(m['late_rate'])}) | "
            f"{m['late_1']} / {m['late_2_3']} / {m['late_4_plus']} |"
        )

    lines.append("")
    return totals, "\n".join(lines)


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Measure line-break position parity against reference PDFs.")
    parser.add_argument("--pairs", required=True, type=Path, help="pairs JSON file (schema_version 1)")
    parser.add_argument("--out", required=True, type=Path, help="sweep output directory containing <label>/cand.pdf")
    parser.add_argument("--report", required=True, type=Path, help="output Markdown report path")
    parser.add_argument("--json", dest="json_out", type=Path, help="optional output JSON report path")
    parser.add_argument("--labels", help="comma-separated subset of labels")
    args = parser.parse_args(argv)

    if shutil.which("pdftotext") is None:
        print("error: Poppler tool 'pdftotext' missing on PATH", file=sys.stderr)
        return 2
    if not args.out.is_dir():
        print(f"error: --out directory not found: {args.out}", file=sys.stderr)
        return 2
    try:
        pairs = load_pairs(args.pairs)
    except (OSError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.labels:
        wanted = {item.strip() for item in args.labels.split(",") if item.strip()}
        pairs = [p for p in pairs if p["label"] in wanted]

    started = time.monotonic()
    results = [measure_pair(pair, args.out) for pair in pairs]
    elapsed = time.monotonic() - started

    totals, markdown = summarize(results, elapsed_seconds=elapsed)

    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(markdown, encoding="utf-8")

    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "schema_version": 1,
            "max_distance": MAX_DISTANCE,
            "totals": totals,
            "pairs": results,
        }
        args.json_out.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    print(
        f"line-ends: {totals['comparable']}/{totals['pairs']} comparable, "
        f"exact {_fmt_pct(totals['exact_rate'])} ({totals['exact']}/{totals['paired']}), "
        f"early {_fmt_pct(totals['early_rate'])}, late {_fmt_pct(totals['late_rate'])}, "
        f"unpaired {_fmt_pct(totals['unpaired_rate'])} in {elapsed:.2f}s"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
