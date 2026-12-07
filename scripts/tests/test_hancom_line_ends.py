#!/usr/bin/env python3
"""Dependency-free unit tests for scripts/hancom-parity/line-ends.py (no Poppler, no documents)."""

from __future__ import annotations

import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve().parents[1] / "hancom-parity" / "line-ends.py"
SPEC = importlib.util.spec_from_file_location("hancom_parity_line_ends", SCRIPT_PATH)
if SPEC is None or SPEC.loader is None:  # pragma: no cover
    raise RuntimeError(f"could not import {SCRIPT_PATH}")
line_ends = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = line_ends
SPEC.loader.exec_module(line_ends)


class LineKeyAndParse(unittest.TestCase):
    def test_keeps_hangul_hanja_digits_latin_only(self):
        # Drops spaces, punctuation, symbols, and isolated Hangul jamo; NFKC-normalizes fullwidth alphanumerics.
        self.assertEqual(line_ends.line_key("1. 가나다 (ABC) 漢字, ２０２６! ※ ㄱㄴ"), "1가나다ABC漢字2026")
        self.assertEqual(line_ends.line_key("   --- ... ※ ()   "), "")

    def test_parses_page_flow_block_line_order_and_drops_empty_keys(self):
        xhtml = (
            '<html xmlns="http://www.w3.org/1999/xhtml"><body><doc>'
            '<page width="595" height="842">'
            "<flow><block>"
            '<line xMin="1" yMin="1" xMax="10" yMax="10">'
            '<word xMin="1" yMin="1" xMax="5" yMax="10">가나&amp;</word>'
            '<word xMin="6" yMin="1" xMax="10" yMax="10">다라</word>'
            "</line>"
            '<line xMin="1" yMin="12" xMax="10" yMax="20">'
            '<word xMin="1" yMin="12" xMax="5" yMax="20">---</word>'
            "</line>"
            "</block></flow>"
            "<flow><block>"
            '<line xMin="1" yMin="30" xMax="10" yMax="40">'
            '<word xMin="1" yMin="30" xMax="10" yMax="40">AB-12</word>'
            "</line>"
            "</block></flow>"
            "</page>"
            '<page width="595" height="842">'
            "<flow><block>"
            '<line xMin="1" yMin="1" xMax="10" yMax="10">'
            '<word xMin="1" yMin="1" xMax="10" yMax="10">漢字끝</word>'
            "</line>"
            "</block></flow>"
            "</page>"
            "</doc></body></html>"
        )
        self.assertEqual(line_ends.parse_bbox_layout_lines(xhtml), ["가나다라", "AB12", "漢字끝"])

    def test_fallback_parser_handles_malformed_xml(self):
        broken = (
            '<page width="595" height="842">\n'
            '<line xMin="1" yMin="1" xMax="10" yMax="10">\n'
            '<word xMin="1" yMin="1" xMax="5" yMax="10">가나&amp;다</word>\n'
            "</line>\n"
            '<line xMin="1" yMin="20" xMax="10" yMax="30">\n'
            '<word xMin="1" yMin="20" xMax="5" yMax="30">라마바</word>\n'
            "</line>\n"
            "</page>"
        )
        self.assertEqual(line_ends.parse_bbox_layout_lines(broken), ["가나다", "라마바"])


class BuildStream(unittest.TestCase):
    def test_concatenates_keys_and_omits_final_line_end(self):
        stream, ends = line_ends.build_stream(["가나, 다!", "...", "라마바", "사아 12"])
        self.assertEqual(stream, "가나다라마바사아12")
        self.assertEqual(ends, [3, 6])

    def test_single_or_empty_lines_yield_no_ends(self):
        self.assertEqual(line_ends.build_stream(["가나다"]), ("가나다", []))
        self.assertEqual(line_ends.build_stream(["...", ""]), ("", []))


class AlignAndClassify(unittest.TestCase):
    def test_exact_line_ends(self):
        ref = ["가나다라마바", "사아자차카타", "파하거너더러"]
        cand = ["가나다라마바", "사아자차카타", "파하거너더러"]
        m = line_ends.compare_line_ends(ref, cand)
        self.assertEqual(m["ref_line_ends"], 2)
        self.assertEqual(m["paired"], 2)
        self.assertEqual(m["unpaired"], 0)
        self.assertEqual(m["exact"], 2)
        self.assertEqual(m["exact_rate"], 1.0)
        self.assertEqual(m["early_total"], 0)
        self.assertEqual(m["late_total"], 0)

    def test_early_break_by_one_char(self):
        # Candidate breaks 1 character earlier than reference: o = 4, m = 5 => d = -1.
        ref = ["가나다라마", "바사아자차"]
        cand = ["가나다라", "마바사아자차"]
        m = line_ends.compare_line_ends(ref, cand)
        self.assertEqual(m["ref_line_ends"], 1)
        self.assertEqual(m["paired"], 1)
        self.assertEqual(m["exact"], 0)
        self.assertEqual(m["early_total"], 1)
        self.assertEqual(m["early_1"], 1)
        self.assertEqual(m["early_2_3"], 0)
        self.assertEqual(m["early_4_plus"], 0)
        self.assertEqual(m["late_total"], 0)

    def test_late_break_by_one_char(self):
        # Candidate breaks 1 character later than reference: o = 5, m = 4 => d = +1.
        ref = ["가나다라", "마바사아자차"]
        cand = ["가나다라마", "바사아자차"]
        m = line_ends.compare_line_ends(ref, cand)
        self.assertEqual(m["ref_line_ends"], 1)
        self.assertEqual(m["paired"], 1)
        self.assertEqual(m["exact"], 0)
        self.assertEqual(m["late_total"], 1)
        self.assertEqual(m["late_1"], 1)
        self.assertEqual(m["early_total"], 0)

    def test_early_and_late_buckets_across_document(self):
        # Build distinct blocks so each break maps unambiguously:
        # 1) exact (d=0), 2) early by 2 (d=-2), 3) early by 4 (d=-4), 4) late by 3 (d=+3), 5) late by 5 (d=+5).
        s1 = "ABCDEFGHIJ"  # 10
        s2 = "KLMNOPQRST"  # 10
        s3 = "abcdefghij"  # 10
        s4 = "klmnopqrst"  # 10
        s5 = "0123456789"  # 10
        s6 = "가나다라마바사아자차"  # 10
        # Reference breaks at: 10, 20, 30, 40, 50
        ref = [s1, s2, s3, s4, s5, s6]
        # Candidate breaks at: 10 (d=0), 18 (d=-2), 26 (d=-4), 43 (d=+3), 55 (d=+5)
        full = "".join(ref)
        cand = [full[0:10], full[10:18], full[18:26], full[26:43], full[43:55], full[55:]]
        m = line_ends.compare_line_ends(ref, cand)
        self.assertEqual(m["ref_line_ends"], 5)
        self.assertEqual(m["paired"], 5)
        self.assertEqual(m["unpaired"], 0)
        self.assertEqual(m["exact"], 1)
        self.assertEqual(m["early_1"], 0)
        self.assertEqual(m["early_2_3"], 1)
        self.assertEqual(m["early_4_plus"], 1)
        self.assertEqual(m["early_total"], 2)
        self.assertEqual(m["late_1"], 0)
        self.assertEqual(m["late_2_3"], 1)
        self.assertEqual(m["late_4_plus"], 1)
        self.assertEqual(m["late_total"], 2)
        self.assertAlmostEqual(m["exact_rate"], 1 / 5)

    def test_unpaired_when_unmapped_or_beyond_max_distance(self):
        # Completely disjoint text -> unmapped -> unpaired.
        m_disjoint = line_ends.compare_line_ends(["가나다라", "마바사아"], ["ABCDEF", "GHIJKL"])
        self.assertEqual(m_disjoint["ref_line_ends"], 1)
        self.assertEqual(m_disjoint["paired"], 0)
        self.assertEqual(m_disjoint["unpaired"], 1)
        self.assertEqual(m_disjoint["unpaired_rate"], 1.0)
        self.assertIsNone(m_disjoint["exact_rate"])

        # Candidate has only one line -> BO is empty -> unpaired.
        m_single_cand = line_ends.compare_line_ends(["가나다라", "마바사아"], ["가나다라마바사아"])
        self.assertEqual(m_single_cand["unpaired"], 1)
        self.assertEqual(m_single_cand["paired"], 0)

        # Boundary check around MAX_DISTANCE (30): 30 is paired, 31 is unpaired.
        prefix = "가나다라마바사아자차카타파하거너더러머버서어저처커터퍼허고노"  # 30 chars
        tail = "도로모보소오조초코토포호구누두루무부수우주추쿠투푸후그느드르므브스으즈츠크트프흐"  # 40 chars
        full = prefix + tail
        # Reference break at 30; candidate break at 60 (d = +30 -> paired) vs 61 (d = +31 -> unpaired).
        m_30 = line_ends.compare_line_ends([full[:30], full[30:]], [full[:60], full[60:]])
        self.assertEqual(m_30["paired"], 1)
        self.assertEqual(m_30["late_4_plus"], 1)
        self.assertEqual(m_30["unpaired"], 0)

        m_31 = line_ends.compare_line_ends([full[:30], full[30:]], [full[:61], full[61:]])
        self.assertEqual(m_31["paired"], 0)
        self.assertEqual(m_31["unpaired"], 1)

    def test_dual_boundary_handles_inserted_tokens_between_lines(self):
        # Candidate has extra digits "999" at the end of line 1 (e.g. missing from reference text extraction).
        ref = ["가나다라마바", "사아자차카타"]
        cand = ["가나다라마바999", "사아자차카타"]
        m = line_ends.compare_line_ends(ref, cand)
        self.assertEqual(m["paired"], 1)
        self.assertEqual(m["exact"], 1)


class SummaryAndPairs(unittest.TestCase):
    def test_summarize_excludes_non_page_comparable_from_totals(self):
        m_ok = line_ends.compare_line_ends(["가나다라", "마바사아"], ["가나다라", "마바사아"])
        m_excl = line_ends.compare_line_ends(["가나다라", "마바사아"], ["가나다", "라마바사아"])
        results = [
            {"label": "P-01", "group": "g", "page_comparable": True, "status": "ok", "metrics": m_ok},
            {"label": "P-02", "group": "g", "page_comparable": False, "status": "ok", "metrics": m_excl},
            {"label": "P-03", "group": "g", "page_comparable": True, "status": "reference_unreadable"},
        ]
        totals, md = line_ends.summarize(results, elapsed_seconds=1.25)
        self.assertEqual(totals["pairs"], 3)
        self.assertEqual(totals["comparable"], 1)
        self.assertEqual(totals["excluded_not_page_comparable"], 1)
        self.assertEqual(totals["unreadable_or_missing"], 1)
        self.assertEqual(totals["ref_line_ends"], 1)
        self.assertEqual(totals["exact"], 1)
        self.assertEqual(totals["early_total"], 0)
        self.assertIn("| P-02 |", md)
        self.assertIn("합계 제외", md)
        self.assertIn("reference_unreadable", md)

    def test_load_pairs_validates_schema_and_resolves_reference(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            ref_pdf = root / "ref.pdf"
            ref_pdf.write_bytes(b"%PDF-1.4")
            pairs_json = root / "pairs.json"
            pairs_json.write_text(
                json.dumps(
                    {
                        "schema_version": 1,
                        "pairs": [
                            {
                                "label": "T-01",
                                "group": "g",
                                "source": "doc.hwp",
                                "reference": "ref.pdf",
                                "page_comparable": True,
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            loaded = line_ends.load_pairs(pairs_json)
            self.assertEqual(len(loaded), 1)
            self.assertEqual(Path(loaded[0]["reference"]), ref_pdf.resolve())


if __name__ == "__main__":
    unittest.main()
