//! PDF export from OUR OWN layout — the paint-IR → krilla bridge (feature `pdf`).
//!
//! Pipeline (so PDF == own-render, NOT a browser print): a [`SemanticDoc`] is paginated + positioned
//! by `hwp-render`/`hwp-typeset` into per-page [`PageLayerTree`]s (paint IR, schemaVersion 3); this
//! module replays each tree's [`PaintOp`]s onto a krilla page — `Glyph` → real text (font subset
//! embedded), `Rect` → filled/stroked path, `Image` → embedded PNG/JPEG (else a stub box). Page size
//! and margins come from the section's [`PageSetup`] (already baked into the placed coordinates and
//! the page width/height, so we only convert units here).
//!
//! Font embedding: we load the SAME face the shaper prefers — the vendored FREE NanumGothic (OFL,
//! Hangul + Latin in one family), then system Korean faces, then a vendored Noto fallback — and hand
//! the bytes to krilla, which subsets to exactly the glyphs we draw. One consistent face for Hangul
//! AND Latin means the PDF glyph SHAPES match our metrics (no AppleGothic-shaped Latin). If NO font is
//! found, glyphs become outline-stub rects so the box stays visible (geometry is still our own); this
//! never panics headless/CI. Use [`is_font_real`] to check which path was taken.
//!
//! Coordinate system: the paint IR is HWPUNIT, page-top-left origin, y-down. krilla's user space is
//! PDF points (1pt = 1/72in), top-left origin, y-down — the SAME orientation — so we only scale by
//! `HWPUNIT_PER_PT` (1in = 7200 HWPUNIT = 72pt ⇒ 100 HWPUNIT/pt). No y-flip needed.

use hwp_model::document::{Block, Inline, LineStyle, Paragraph, SemanticDoc};
use hwp_model::font_class::{bundled_face, classify, BundledFace, FontCategory};
use hwp_model::layout::{PageLayerTree, PaintOp};
use hwp_model::prelude::FontMetricsProvider;
use hwp_model::types::{Color, HwpUnit};
use hwp_typeset::{BlockKind, PlacedDoc, PlacedGlyph, PlacedGlyphOrigin, UndrawnShape};
use std::collections::HashSet;

use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{
    Fill, LineCap as KrillaLineCap, LineJoin as KrillaLineJoin, Stroke, StrokeDash,
};
use krilla::text::{Font, TextDirection};
use krilla::Document;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::svg_fragment::{
    DominantBaseline, Fragment, LineCap as SvgLineCap, LineJoin as SvgLineJoin, PathCommand,
    Primitive as SvgPrimitive, Style as SvgStyle, TextAnchor, TextPrimitive,
};

/// 1 PDF point = 1/72 inch; 1 inch = 7200 HWPUNIT ⇒ 100 HWPUNIT per point.
const HWPUNIT_PER_PT: f64 = 7200.0 / 72.0;

/// HWPUNIT → PDF points.
fn pt(v: f64) -> f32 {
    (v / HWPUNIT_PER_PT) as f32
}

/// Same candidate list the shaper prefers — vendored NanumGothic first (one free face for Hangul +
/// Latin so the embedded shapes match our metrics), then system Korean faces, then a Noto fallback.
/// krilla subsets whichever loads first to exactly the glyphs we draw.
const FONT_CANDIDATES: &[(&str, u32)] = &[
    // Vendored FREE font (OFL) FIRST — the SAME face the shaper prefers, so the PDF embeds and draws
    // every glyph (Hangul AND Latin) in NanumGothic, matching our own metrics. This is what fixes the
    // Latin glyph SHAPES (no more AppleGothic-shaped Latin) on the PDF/own-render path.
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ),
        0,
    ),
    ("/System/Library/Fonts/Supplemental/AppleGothic.ttf", 0),
    ("/System/Library/Fonts/Supplemental/AppleMyungjo.ttf", 0),
    ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
    ("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc", 0),
    (
        "/usr/share/fonts/opentype/noto/NotoSansCJKkr-Regular.otf",
        0,
    ),
    ("/usr/share/fonts/truetype/nanum/NanumGothic.ttf", 0),
    // Vendored in hwp-typeset (drop a Noto Sans KR there to make CI deterministic).
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hwp-typeset/assets/NotoSansKR-Regular.ttf"
        ),
        0,
    ),
];

/// Bold faces for bold runs — vendored NanumGothic-Bold first, then Linux Nanum bold. If none load,
/// bold runs fall back to the regular face (no synthetic bolding). macOS AppleGothic ships no separate
/// bold file, so the bundled NanumGothic-Bold is what gives the gov-doc its visible bold weight.
const BOLD_FONT_CANDIDATES: &[(&str, u32)] = &[
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Bold.ttf"
        ),
        0,
    ),
    ("/usr/share/fonts/truetype/nanum/NanumGothicBold.ttf", 0),
];

/// SERIF (명조/바탕) faces for glyphs whose document face classifies as [`FontCategory::Serif`] (issue
/// 058).
///
/// **번들 OFL 명조가 1순위다** (이슈 288). 예전에는 시스템 폰트가 먼저였는데, 그러면 같은 문서가
/// macOS 에서는 AppleMyungjo, 리눅스에서는 Noto Serif(있으면), CI 에서는 **명조 슬롯이 비어 고딕**으로
/// 나갔다 — 플랫폼마다 결과가 달랐다. 본문 고딕은 이미 번들이 1순위인데([`FONT_CANDIDATES`])
/// 명조만 아니어서 대칭이 깨져 있었다.
///
/// R8 도 "명조(serif) → Nanum Myeongjo(OFL)" 로 라우팅한다고 적었는데, 실제로는 재배포할 수 없는
/// 시스템 폰트가 먼저 잡히고 있었다. 시스템 후보는 **번들이 없는 체크아웃을 위한 보조**로 남긴다.
///
/// 하나도 안 잡히면 슬롯이 `None` 이고 명조 글자는 고딕 본문 얼굴로 그려진다(058 이전 동작).
/// wasm/web 경로에서는 패밀리 이름으로 **주입**된다 ([`EmbedFont::from_injected`]).
const SERIF_FONT_CANDIDATES: &[(&str, u32)] = &[
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Regular.ttf"
        ),
        0,
    ),
    ("/System/Library/Fonts/Supplemental/AppleMyungjo.ttf", 0),
    (
        "/usr/share/fonts/opentype/noto/NotoSerifCJKkr-Regular.otf",
        0,
    ),
    ("/usr/share/fonts/truetype/noto/NotoSerifCJK-Regular.ttc", 0),
    ("/usr/share/fonts/truetype/nanum/NanumMyeongjo.ttf", 0),
];

/// SERIF **BOLD** 후보 (이슈 288).
///
/// 이슈 6 이 serif+bold 런(정부 양식 헤더의 흔한 조합)이 serif REGULAR 로 떨어져 **화면의 볼드가
/// PDF 에서 사라지는** 문제를 고쳤지만, 네이티브 경로는 "번들 serif 자체가 없다" 며 `None` 으로
/// 두었다. 번들 명조 볼드가 실제로 있으므로 채운다.
const SERIF_BOLD_FONT_CANDIDATES: &[(&str, u32)] = &[
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Bold.ttf"
        ),
        0,
    ),
    ("/usr/share/fonts/truetype/nanum/NanumMyeongjoBold.ttf", 0),
];

/// 얼굴별 원문자 커버리지 (이슈 287).
///
/// **왜 얼굴마다 물어야 하나**: 번들 NanumGothic 은 원문자를 하나도 못 그리지만, 시스템
/// 명조(AppleMyungjo)는 그린다. 무조건 폴백으로 보내면 **그릴 수 있던 얼굴에서 글리프를
/// 뺏어** 그 문서의 서체가 본문과 따로 놀게 된다. 그래서 "못 그릴 때만" 으로 좁힌다.
#[derive(Default, Clone)]
struct EnclosedCoverage {
    body: HashSet<char>,
    bold: HashSet<char>,
    serif: HashSet<char>,
    serif_bold: HashSet<char>,
}

/// 이 얼굴이 **실제로 그릴 수 있는** 원문자들.
///
/// **글자 단위로 재야 한다.** 처음에는 블록마다 첫 글자만 보고 "이 블록을 덮는다" 고 판정했는데,
/// 실제 렌더에서 `㊀㋀`(U+3280~)이 빈 네모로 나왔다 — macOS 명조가 `㈀`(U+3200)은 갖고
/// U+3280 부터는 없는데, 첫 글자만 보고 덮는다고 오판한 것이다. **한 블록 안에서도 얼굴마다
/// 가진 범위가 다르다.**
///
/// 범위가 450자 남짓이라 로드 시점에 전수 조회해도 비용이 없다. 파싱 실패는 빈 집합 —
/// 못 그린다고 보고 폴백이 걸린다(안전한 쪽).
fn enclosed_coverage(bytes: &[u8], index: u32) -> HashSet<char> {
    let Ok(face) = ttf_parser::Face::parse(bytes, index) else {
        return HashSet::new();
    };
    ENCLOSED_RANGES
        .iter()
        .chain(&[BALLOT_BOXES])
        .flat_map(|&(lo, hi)| (lo as u32..=hi as u32).filter_map(char::from_u32))
        .filter(|&ch| face.glyph_index(ch).is_some())
        .collect()
}

/// A loaded text face for embedding, paired with the path it came from (diagnostics) and whether it
/// is a real Korean-capable face vs. a last-resort fallback.
struct EmbedFont {
    font: Font,
    /// Bold face for bold runs; `None` → bold runs draw with the regular face (no synthetic bolding).
    bold: Option<Font>,
    /// SERIF (명조/바탕) face for glyphs whose document face classifies as [`FontCategory::Serif`] (issue
    /// 058). `None` → 명조 glyphs draw with the gothic body face (pre-058 behavior). Discovered from the
    /// system on native, or INJECTED by family name on wasm/web.
    serif: Option<Font>,
    /// SERIF **BOLD** companion (이슈 6): a serif+bold run (헤더가 명조 볼드인 정부 양식이 흔하다) drew
    /// with the serif REGULAR before, so the PDF silently lost the weight the screen shows (화면은
    /// `@font-face … font-weight:700` 로 진짜 볼드). `None` → pre-fix fallback (serif regular).
    serif_bold: Option<Font>,
    /// EVERY parseable injected face by its EXACT family name (폰트 제공): a glyph whose IR `font`
    /// names a registered family (the own-render explicit-family bypass stamps it verbatim) embeds
    /// with THAT face — e.g. a run set to "Pretendard" ships real Pretendard, not the class
    /// substitute. Empty on the discover/native path (no behavior change without injection).
    extra: Vec<(String, Font)>,
    /// 원문자 전용 얼굴 (이슈 287). `None` → 예전처럼 빈칸으로 나간다(회귀 없음).
    enclosed: Option<Font>,
    /// 각 얼굴이 원문자를 **그릴 수 있는지**. 폴백은 못 그리는 얼굴에만 건다 — 시스템 명조처럼
    /// 이미 가진 얼굴에서 뺏으면 그 문서의 서체 충실도가 되레 떨어진다.
    enclosed_cover: EnclosedCoverage,
    path: String,
    /// True when a candidate from [`FONT_CANDIDATES`] loaded (Korean-capable). False = no font found
    /// (glyphs become stub rects so the box stays visible).
    real: bool,
}

/// 원문자(①②③ ⓐ ㉠ …) 전용 폴백 얼굴 (이슈 287 — #253 수리).
///
/// 번들 4종 어디에도 이 글리프가 없다(`cmap` 직접 파싱으로 확인: NanumGothic 은 0/7,
/// NanumMyeongjo 는 한글 원문자 ㉠ 만). 그래서 **번들끼리의 폴백으로는 못 고친다.**
///
/// 본문 폰트를 바꾸지 않는 이유는 어드밴스가 움직이면 줄 수·쪽수가 따라 움직여 조판
/// 게이트가 흔들리기 때문이다. 그리기 함수는 **글자 하나를 고정 좌표에** 그리므로,
/// 그 글자에 한해 얼굴만 바꾸면 **레이아웃이 전혀 안 움직인다.**
const ENCLOSED_FONT_CANDIDATES: &[(&str, u32)] = &[(
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/AutoHwpEnclosed-Regular.ttf"
    ),
    0,
)];

/// 폴백 얼굴이 맡는 코드포인트 범위.
///
/// 서브셋에 실제로 들어 있는 블록과 **같아야** 한다 — 없는 글자를 폴백으로 보내면 거기서도
/// 빈칸이 나오고, 원래 얼굴이 그릴 수 있었을 글자를 뺏는 셈이 된다.
const ENCLOSED_RANGES: &[(char, char)] = &[
    ('\u{2460}', '\u{24FF}'), // Enclosed Alphanumerics — ①⑴⒜Ⓐ
    ('\u{2776}', '\u{2793}'), // Dingbat circled — ❶❷
    ('\u{3200}', '\u{32FF}'), // Enclosed CJK Letters and Months — ㈀㈎㉠㉮㊀㋀
];

/// 확인란 ☐ ☑ ☒ — the bundled faces and the fallback subset have none of them; [`paint_ballot_box`] draws the
/// ones the chosen face lacks.
const BALLOT_BOXES: (char, char) = ('\u{2610}', '\u{2612}');

/// 이 글자를 폴백 얼굴로 그려야 하는가.
pub(crate) fn is_enclosed_glyph(ch: char) -> bool {
    ENCLOSED_RANGES.iter().any(|&(lo, hi)| ch >= lo && ch <= hi)
}

impl EmbedFont {
    /// Load the first parseable candidate as a krilla [`Font`] (+ a bold companion when available).
    /// `None` only if NO candidate exists on this machine — callers then render glyphs as stub boxes
    /// (never panic).
    fn discover() -> Option<EmbedFont> {
        for &(path, index) in FONT_CANDIDATES {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let body_covers = enclosed_coverage(&bytes, index);
            if let Some(font) = Font::new(bytes.into(), index) {
                let bold = Self::discover_from_with_cover(BOLD_FONT_CANDIDATES);
                let serif = Self::discover_from_with_cover(SERIF_FONT_CANDIDATES);
                let serif_bold = Self::discover_from_with_cover(SERIF_BOLD_FONT_CANDIDATES);
                let enclosed_cover = EnclosedCoverage {
                    body: body_covers,
                    bold: bold.as_ref().map(|(_, c)| c.clone()).unwrap_or_default(),
                    serif: serif.as_ref().map(|(_, c)| c.clone()).unwrap_or_default(),
                    serif_bold: serif_bold
                        .as_ref()
                        .map(|(_, c)| c.clone())
                        .unwrap_or_default(),
                };
                return Some(EmbedFont {
                    font,
                    bold: bold.map(|(f, _)| f),
                    serif: serif.map(|(f, _)| f),
                    // 이슈 288 — 번들 명조 볼드가 실재하므로 채운다. 예전 주석은 "번들 serif 자체가
                    // 없다" 였는데 그건 번들 명조가 추가되기 전에 쓰인 문장이다.
                    serif_bold: serif_bold.map(|(f, _)| f),
                    extra: Vec::new(),
                    enclosed: Self::discover_from(ENCLOSED_FONT_CANDIDATES),
                    enclosed_cover,
                    path: path.to_string(),
                    real: true,
                });
            }
        }
        None
    }

    /// Load the first parseable candidate from `candidates` as a krilla [`Font`], or `None`. Shared by
    /// the bold ([`BOLD_FONT_CANDIDATES`]) and serif ([`SERIF_FONT_CANDIDATES`]) auxiliary slots.
    fn discover_from(candidates: &[(&str, u32)]) -> Option<Font> {
        Self::discover_from_with_cover(candidates).map(|(font, _)| font)
    }

    /// [`discover_from`] + 그 얼굴이 원문자를 그릴 수 있는지 (이슈 287).
    ///
    /// 커버리지는 **여기서** 재야 한다 — 바이트가 손에 있는 유일한 지점이고, krilla `Font` 는
    /// 글리프 조회를 공개하지 않는다. 로드 시점 한 번이라 비용도 거기서 끝난다.
    fn discover_from_with_cover(candidates: &[(&str, u32)]) -> Option<(Font, HashSet<char>)> {
        for &(path, index) in candidates {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let covers = enclosed_coverage(&bytes, index);
            if let Some(font) = Font::new(bytes.into(), index) {
                return Some((font, covers));
            }
        }
        None
    }

    /// Build an [`EmbedFont`] from CALLER-INJECTED bytes (the wasm/web path where `std::fs` has no
    /// fonts — issue 018). The first parseable `(family, bytes)` becomes the body face; per the issue,
    /// v1 does NOT do document-level font-family matching (that's a follow-up) — the injected face is
    /// simply used as the default face for ALL runs. Bold runs reuse the regular face (no synthetic
    /// bolding) unless an injected family name contains "bold". `None` if nothing parses → the caller
    /// falls back to `discover` (native) or stub boxes (wasm). TTF/OTF single-face bytes only (krilla's
    /// `simple-text` can't take a TTC collection).
    fn from_injected(injected: &[(String, Vec<u8>)]) -> Option<EmbedFont> {
        // Best-effort bold: an injected face whose family hints "bold" backs bold runs (still v1-simple
        // — no family-to-run mapping). Parsed lazily so a non-bold-only injection costs nothing.
        // 이슈 6: 명조 볼드("Nanum Myeongjo Bold")가 먼저 등록돼도 **본문 고딕 볼드 슬롯을 가로채지
        // 않도록** serif 로 분류되는 bold 는 제외한다(그건 아래 `serif_bold` 로 간다). serif-bold 밖에
        // 없으면 예전처럼 그거라도 쓴다(정직한 최선).
        let is_bold = |family: &str| family.to_ascii_lowercase().contains("bold");
        let bold = injected
            .iter()
            .find(|(family, _)| is_bold(family) && classify(family) != FontCategory::Serif)
            .or_else(|| injected.iter().find(|(family, _)| is_bold(family)))
            .and_then(|(_, bytes)| Font::new(bytes.clone().into(), 0));
        // 이슈 6: serif + bold 런(정부 양식 헤더의 흔한 조합)이 serif REGULAR 로 떨어져 화면의 볼드가
        // PDF 에서 사라졌다. serif 로 분류되는 bold 주입 face 를 별도 슬롯에 담는다.
        let serif_bold = injected
            .iter()
            .find(|(family, _)| is_bold(family) && classify(family) == FontCategory::Serif)
            .and_then(|(_, bytes)| Font::new(bytes.clone().into(), 0));
        // Issue 058: an injected face whose family classifies 명조/serif (e.g. "Noto Serif KR") backs the
        // serif slot, so 명조 glyphs (whose IR `font` is the serif substitute) draw with it. A "bold"
        // serif is skipped here (it feeds the bold slot); serif+bold falls back to the serif regular.
        let serif = injected
            .iter()
            .find(|(family, _)| !is_bold(family) && classify(family) == FontCategory::Serif)
            .and_then(|(_, bytes)| Font::new(bytes.clone().into(), 0));
        // The BODY (default gothic) face: the first injected face that is NOT the serif/bold slot, so a
        // host that injects [NanumGothic, Noto Serif KR] keeps NanumGothic as the body (and the metric
        // path — `own_render_fonts_with` — picks the same first face). Falls back to the first parseable.
        let body = injected
            .iter()
            .find(|(family, _)| !is_bold(family) && classify(family) != FontCategory::Serif)
            .or_else(|| injected.iter().find(|(f, _)| !is_bold(f)))
            .or_else(|| injected.first());
        let (family, bytes) = body?;
        let font = Font::new(bytes.clone().into(), 0)?;
        // 폰트 제공: keep EVERY parseable injected face by family for the per-glyph explicit match.
        let extra = injected
            .iter()
            .filter_map(|(fam, b)| Font::new(b.clone().into(), 0).map(|f| (fam.clone(), f)))
            .collect();
        Some(EmbedFont {
            font,
            bold,
            serif,
            serif_bold,
            extra,
            path: format!("injected:{family}"),
            // 주입(wasm/web) 경로는 호스트가 어떤 얼굴을 줄지 모르므로 **보수적으로 false** —
            // 원문자는 전용 얼굴로 그린다. 주입 얼굴이 이미 그릴 수 있어도 손해는 서체 차이뿐이고,
            // 반대로 못 그리는데 안 걸면 빈칸이 나간다.
            enclosed_cover: EnclosedCoverage::default(),
            enclosed: Self::discover_from(ENCLOSED_FONT_CANDIDATES),
            real: true,
        })
    }
}

/// Options for [`export_pdf`].
#[derive(Clone, Debug, Default)]
pub struct PdfOptions {
    /// Document title for the PDF metadata (optional).
    pub title: Option<String>,
}

/// Content-free visual regions derived from the exact placement that produced a PDF. Coordinates
/// are HWPUNIT in page space; no glyph text, model address, file path, font path, or binary id is
/// exposed. The candidate hash binds this evidence to one exact PDF byte stream.
#[derive(Clone, Debug, Serialize)]
pub struct PdfVisualEvidence {
    pub schema_version: u32,
    pub coordinate_space: &'static str,
    pub candidate_pdf_sha256: String,
    pub pages: Vec<PdfPageVisualEvidence>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PdfPageVisualEvidence {
    pub page: usize,
    pub width: f64,
    pub height: f64,
    /// Paragraph page-fragments that intentionally paint no text. They are content-free evidence,
    /// not missing-ink regions, and therefore never enter pixel scoring.
    pub intentional_blank_text_regions: usize,
    pub regions: Vec<PdfVisualRegion>,
    /// 칸 안 잘림(#534, schema v5): table cells on this page whose content did not fit a fixed-height
    /// cell and was partly not drawn. Report-only — never scored. Carries no text, cell address, or
    /// source identity; only the cell box (clamped to the page) and how much was left undrawn.
    pub clipped_cell_text: Vec<PdfClippedCellText>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PdfClippedCellText {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub hidden_lines: usize,
    pub hidden_tables: usize,
}

/// The page's clipped cells as content-free evidence; cells outside the page box are dropped. A page
/// without a positive finite box (a corrupt or hostile page size) yields no evidence instead of
/// panicking in `clamp` — the same guard as [`push_visual_region`].
fn clipped_cell_text(page: &hwp_typeset::PlacedPage) -> Vec<PdfClippedCellText> {
    let (width, height) = (page.width, page.height);
    if !(width.is_finite() && height.is_finite()) || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    page.clipped_cells
        .iter()
        .filter(|cell| {
            [cell.x, cell.y, cell.w, cell.h]
                .iter()
                .all(|v| v.is_finite())
        })
        .filter_map(|cell| {
            let left = cell.x.clamp(0.0, width);
            let top = cell.y.clamp(0.0, height);
            let right = (cell.x + cell.w).clamp(0.0, width);
            let bottom = (cell.y + cell.h).clamp(0.0, height);
            (right > left && bottom > top).then_some(PdfClippedCellText {
                x: left,
                y: top,
                w: right - left,
                h: bottom - top,
                hidden_lines: cell.hidden_lines,
                hidden_tables: cell.hidden_tables,
            })
        })
        .collect()
}

#[derive(Clone, Debug, Serialize)]
pub struct PdfVisualRegion {
    pub id: String,
    pub category: &'static str,
    /// Text regions are `painted` when the exact placement contains a glyph in the block band, or
    /// `expected-missing` when source-visible text produced no glyph there. Non-text regions use
    /// `not-applicable`. This exposes a layout evidence failure without leaking text or addresses.
    pub paint_status: &'static str,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub clipped: bool,
    /// Source-neutral aggregate origin for glyphs inside this exact placed paragraph band.
    pub glyph_provenance: &'static str,
    /// Baseline-anchored EM union from the same placement. `None` for non-text or missing paint.
    pub placed_em_bounds_hwpunit: Option<PdfVisualBounds>,
    /// Report-only comparison between one strict first-party HWP5 source line and this paragraph
    /// placement. It is never an input to layout or PDF paint and carries no text or binary fields.
    pub source_line_transform: PdfSourceLineTransform,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PdfVisualBounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PdfSourceLineGeometry {
    pub vertical_pos: HwpUnit,
    pub height: HwpUnit,
    pub text_height: HwpUnit,
    pub baseline: HwpUnit,
    pub line_spacing: HwpUnit,
    pub column_start: HwpUnit,
    pub segment_width: HwpUnit,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PdfPlacedLineGeometry {
    pub em_x_from_band: f64,
    pub em_top_from_band: f64,
    pub em_baseline_from_band: f64,
    pub em_width: f64,
    pub em_height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PdfSourceLineDelta {
    pub em_x_minus_column_start: f64,
    pub em_baseline_minus_source_baseline: f64,
    pub band_y_minus_source_vertical_pos: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PdfSourceLineTransform {
    pub status: &'static str,
    pub axis_class: &'static str,
    pub source: Option<PdfSourceLineGeometry>,
    pub placed: Option<PdfPlacedLineGeometry>,
    pub delta: Option<PdfSourceLineDelta>,
}

impl PdfSourceLineTransform {
    fn unavailable(status: &'static str) -> Self {
        Self {
            status,
            axis_class: "unavailable",
            source: None,
            placed: None,
            delta: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct VisualRegionClassification {
    paint_status: &'static str,
    glyph_provenance: &'static str,
    placed_em_bounds_hwpunit: Option<PdfVisualBounds>,
    source_line_transform: PdfSourceLineTransform,
}

/// Result of a PDF export: the bytes plus what font path (if any) backed the glyphs.
#[derive(Clone, Debug)]
pub struct PdfExport {
    pub bytes: Vec<u8>,
    pub pages: usize,
    /// Path of the embedded font, or `None` when no Korean face was found (glyphs are stub boxes).
    pub font_path: Option<String>,
    /// Per-page proof that every produced paint operation was either replayed or explicitly stubbed.
    pub replay: Vec<PdfPageReplayStats>,
    /// Bounded capability failures. An unsupported SVG never becomes an unexplained blank object.
    pub diagnostics: Vec<PdfCapabilityDiagnostic>,
    /// What the placement deliberately did not draw (e.g. a page number turned off for a section).
    /// Report-only: unlike [`Self::diagnostics`] these are not paint failures, so callers that gate on
    /// capability diagnostics (printing, verification) are unaffected.
    pub notices: Vec<PdfNotice>,
    /// Additive report-only regions from the same placement and font provider as `bytes`.
    pub visual_evidence: PdfVisualEvidence,
}

fn push_visual_region(
    regions: &mut Vec<PdfVisualRegion>,
    counters: &mut [usize; 4],
    category_index: usize,
    category: &'static str,
    classification: VisualRegionClassification,
    page_size: (f64, f64),
    raw: (f64, f64, f64, f64),
) -> Result<(), String> {
    let (page_width, page_height) = page_size;
    let (x, y, w, h) = raw;
    if ![page_width, page_height, x, y, w, h]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err("pdf.visual_evidence.non_finite_geometry".into());
    }
    if page_width <= 0.0 || page_height <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    let raw_right = x + w;
    let raw_bottom = y + h;
    let left = x.clamp(0.0, page_width);
    let top = y.clamp(0.0, page_height);
    let right = raw_right.clamp(0.0, page_width);
    let bottom = raw_bottom.clamp(0.0, page_height);
    if right <= left || bottom <= top {
        return Ok(());
    }
    counters[category_index] += 1;
    regions.push(PdfVisualRegion {
        id: format!("{category}-{:04}", counters[category_index]),
        category,
        paint_status: classification.paint_status,
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
        clipped: left != x || top != y || right != raw_right || bottom != raw_bottom,
        glyph_provenance: classification.glyph_provenance,
        placed_em_bounds_hwpunit: classification.placed_em_bounds_hwpunit,
        source_line_transform: classification.source_line_transform,
    });
    Ok(())
}

fn source_line_transform(
    paragraph: &Paragraph,
    block: &hwp_typeset::PlacedBlock,
    glyph_provenance: &'static str,
    placed_em_bounds_hwpunit: Option<PdfVisualBounds>,
) -> PdfSourceLineTransform {
    if paragraph.dirty.is_dirty() {
        return PdfSourceLineTransform::unavailable("edited");
    }
    let [source] = paragraph.source_line_geometry.as_slice() else {
        return PdfSourceLineTransform::unavailable(if paragraph.source_line_geometry.is_empty() {
            "missing"
        } else {
            "multi-line-ambiguous"
        });
    };
    if glyph_provenance != "source-text" {
        return PdfSourceLineTransform::unavailable("non-source-text");
    }
    let Some(em) = placed_em_bounds_hwpunit else {
        return PdfSourceLineTransform::unavailable("missing-placement");
    };
    let placed = PdfPlacedLineGeometry {
        em_x_from_band: em.x - block.x,
        em_top_from_band: em.y - block.y,
        em_baseline_from_band: em.y + em.h - block.y,
        em_width: em.w,
        em_height: em.h,
    };
    let delta = PdfSourceLineDelta {
        em_x_minus_column_start: placed.em_x_from_band - f64::from(source.column_start),
        em_baseline_minus_source_baseline: placed.em_baseline_from_band
            - f64::from(source.baseline),
        band_y_minus_source_vertical_pos: block.y - f64::from(source.vertical_pos),
    };
    if ![
        placed.em_x_from_band,
        placed.em_top_from_band,
        placed.em_baseline_from_band,
        placed.em_width,
        placed.em_height,
        delta.em_x_minus_column_start,
        delta.em_baseline_minus_source_baseline,
        delta.band_y_minus_source_vertical_pos,
    ]
    .into_iter()
    .all(f64::is_finite)
    {
        return PdfSourceLineTransform::unavailable("non-finite-placement");
    }
    let horizontal = delta.em_x_minus_column_start.abs() > f64::EPSILON;
    let vertical = delta.em_baseline_minus_source_baseline.abs() > f64::EPSILON;
    let axis_class = match (horizontal, vertical) {
        (false, false) => "exact",
        (true, false) => "horizontal-only",
        (false, true) => "vertical-only",
        (true, true) => "horizontal-and-vertical",
    };
    PdfSourceLineTransform {
        status: "single-line",
        axis_class,
        source: Some(PdfSourceLineGeometry {
            vertical_pos: source.vertical_pos,
            height: source.height,
            text_height: source.text_height,
            baseline: source.baseline,
            line_spacing: source.line_spacing,
            column_start: source.column_start,
            segment_width: source.segment_width,
        }),
        placed: Some(placed),
        delta: Some(delta),
    }
}

fn paragraph_expects_text_paint(paragraph: &Paragraph) -> bool {
    paragraph.runs.iter().any(|run| {
        run.content.iter().any(|inline| {
            matches!(inline, Inline::Text(text) if text.chars().any(|ch| !matches!(ch, ' ' | '\t' | '\n')))
        })
    })
}

fn block_band_contains_glyph(
    page: &hwp_typeset::PlacedPage,
    block: &hwp_typeset::PlacedBlock,
) -> bool {
    let right = block.x + block.w;
    let bottom = block.y + block.h;
    page.glyphs.iter().any(|glyph| {
        glyph.x >= block.x
            && glyph.x <= right
            && glyph.baseline >= block.y
            && glyph.baseline <= bottom
    })
}

fn glyphs_in_block_band<'a>(
    page: &'a hwp_typeset::PlacedPage,
    block: &hwp_typeset::PlacedBlock,
) -> Vec<&'a PlacedGlyph> {
    let right = block.x + block.w;
    let bottom = block.y + block.h;
    page.glyphs
        .iter()
        .filter(|glyph| {
            glyph.x >= block.x
                && glyph.x <= right
                && glyph.baseline >= block.y
                && glyph.baseline <= bottom
        })
        .collect()
}

fn glyph_origin_label(origin: PlacedGlyphOrigin) -> &'static str {
    match origin {
        PlacedGlyphOrigin::SourceText => "source-text",
        PlacedGlyphOrigin::GeneratedMarker => "generated-marker",
        PlacedGlyphOrigin::PageDecoration => "page-decoration",
        PlacedGlyphOrigin::Unknown => "unknown",
    }
}

fn text_glyph_evidence(
    page: &hwp_typeset::PlacedPage,
    block: &hwp_typeset::PlacedBlock,
) -> (&'static str, Option<PdfVisualBounds>) {
    let glyphs = glyphs_in_block_band(page, block);
    let Some(first) = glyphs.first() else {
        return ("unknown", None);
    };
    let first_origin = first.origin;
    let provenance = if glyphs.iter().all(|glyph| glyph.origin == first_origin) {
        glyph_origin_label(first_origin)
    } else {
        "mixed"
    };
    let raw_left = glyphs
        .iter()
        .map(|glyph| glyph.x)
        .fold(f64::INFINITY, f64::min);
    let raw_top = glyphs
        .iter()
        .map(|glyph| glyph.baseline - glyph.size)
        .fold(f64::INFINITY, f64::min);
    let raw_right = glyphs
        .iter()
        .map(|glyph| glyph.x + glyph.size)
        .fold(f64::NEG_INFINITY, f64::max);
    let raw_bottom = glyphs
        .iter()
        .map(|glyph| glyph.baseline)
        .fold(f64::NEG_INFINITY, f64::max);
    let left = raw_left.clamp(0.0, page.width);
    let top = raw_top.clamp(0.0, page.height);
    let right = raw_right.clamp(0.0, page.width);
    let bottom = raw_bottom.clamp(0.0, page.height);
    let bounds = (right > left && bottom > top).then_some(PdfVisualBounds {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    });
    (provenance, bounds)
}

fn paragraph_paint_status(
    paragraph: &Paragraph,
    page: &hwp_typeset::PlacedPage,
    block: &hwp_typeset::PlacedBlock,
) -> Option<&'static str> {
    if block_band_contains_glyph(page, block) {
        Some("painted")
    } else if paragraph_expects_text_paint(paragraph) {
        Some("expected-missing")
    } else {
        None
    }
}

fn visual_evidence(
    placed: &PlacedDoc,
    doc: &SemanticDoc,
    candidate_pdf_sha256: String,
) -> Result<PdfVisualEvidence, String> {
    let mut pages = Vec::with_capacity(placed.pages.len());
    for (page_index, page) in placed.pages.iter().enumerate() {
        let mut regions = Vec::new();
        let mut counters = [0usize; 4];
        let mut intentional_blank_text_regions = 0usize;
        for block in page
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Paragraph)
        {
            let paragraph = doc
                .sections
                .get(block.section)
                .and_then(|section| section.blocks.get(block.block))
                .and_then(|block| match block {
                    Block::Paragraph(paragraph) => Some(paragraph),
                    Block::Table(_) => None,
                })
                .ok_or_else(|| "pdf.visual_evidence.paragraph_provenance_mismatch".to_string())?;
            let Some(paint_status) = paragraph_paint_status(paragraph, page, block) else {
                counters[0] += 1;
                intentional_blank_text_regions += 1;
                continue;
            };
            let (glyph_provenance, placed_em_bounds_hwpunit) = text_glyph_evidence(page, block);
            let source_line_transform =
                source_line_transform(paragraph, block, glyph_provenance, placed_em_bounds_hwpunit);
            push_visual_region(
                &mut regions,
                &mut counters,
                0,
                "text",
                VisualRegionClassification {
                    paint_status,
                    glyph_provenance,
                    placed_em_bounds_hwpunit,
                    source_line_transform,
                },
                (page.width, page.height),
                (block.x, block.y, block.w, block.h),
            )?;
        }
        for table in &page.tables {
            push_visual_region(
                &mut regions,
                &mut counters,
                1,
                "table",
                VisualRegionClassification {
                    paint_status: "not-applicable",
                    glyph_provenance: "not-applicable",
                    placed_em_bounds_hwpunit: None,
                    source_line_transform: PdfSourceLineTransform::unavailable("not-applicable"),
                },
                (page.width, page.height),
                (table.x, table.y, table.w, table.h),
            )?;
        }
        for image in page.images.iter().filter(|image| !image.is_background) {
            let (category_index, category) = if image.svg.is_some() {
                (3, "object")
            } else {
                (2, "image")
            };
            push_visual_region(
                &mut regions,
                &mut counters,
                category_index,
                category,
                VisualRegionClassification {
                    paint_status: "not-applicable",
                    glyph_provenance: "not-applicable",
                    placed_em_bounds_hwpunit: None,
                    source_line_transform: PdfSourceLineTransform::unavailable("not-applicable"),
                },
                (page.width, page.height),
                (image.x, image.y, image.w, image.h),
            )?;
        }
        pages.push(PdfPageVisualEvidence {
            page: page_index + 1,
            width: page.width,
            height: page.height,
            intentional_blank_text_regions,
            regions,
            clipped_cell_text: clipped_cell_text(page),
        });
    }
    Ok(PdfVisualEvidence {
        schema_version: 5,
        coordinate_space: "HWPUNIT",
        candidate_pdf_sha256,
        pages,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PdfReplayCounts {
    pub produced: usize,
    pub replayed: usize,
    pub stubbed: usize,
}

impl PdfReplayCounts {
    fn produced_replayed(&mut self) {
        self.produced += 1;
        self.replayed += 1;
    }

    fn produced_stubbed(&mut self) {
        self.produced += 1;
        self.stubbed += 1;
    }

    fn is_balanced(&self) -> bool {
        self.produced == self.replayed + self.stubbed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PdfPageReplayStats {
    pub page_index: usize,
    pub text: PdfReplayCounts,
    /// Rect/Line paint operations are the table and page-geometry lane in schema v1.
    pub table_geometry: PdfReplayCounts,
    pub image: PdfReplayCounts,
    pub equation: PdfReplayCounts,
    pub chart: PdfReplayCounts,
}

impl PdfPageReplayStats {
    fn is_balanced(&self) -> bool {
        self.text.is_balanced()
            && self.table_geometry.is_balanced()
            && self.image.is_balanced()
            && self.equation.is_balanced()
            && self.chart.is_balanced()
    }
}

/// One report-only notice about content the placement chose not to draw. `kind` groups notices
/// (`page-number`); `code` is the stable machine-readable reason. No source content is copied here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfNotice {
    pub page_index: usize,
    pub kind: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfCapabilityDiagnostic {
    pub page_index: usize,
    pub op_index: usize,
    pub kind: String,
    /// Stable machine-readable code; source SVG/content is intentionally never copied here.
    pub code: String,
}

/// True iff a real (Korean-capable) font is available to embed — i.e. a future [`export_pdf`] will
/// render glyphs as real, selectable text rather than stub boxes. Diagnostics for the CLI/tests.
pub fn is_font_real() -> bool {
    EmbedFont::discover().map(|f| f.real).unwrap_or(false)
}

/// Export `doc` to a PDF byte buffer, driving OUR paginator/placer over `fonts` (inject
/// `hwp_typeset::RealFontMetrics` under `--features shaper`, else `ApproxFontMetrics`). Every page of
/// the paint IR is replayed onto a krilla page so the PDF matches own-render. Korean glyphs embed a
/// subset of the DISCOVERED face (`std::fs` candidates). Returns the bytes + page count + the embedded
/// font path.
///
/// This is the NATIVE entry point (viewer/CLI) and its behavior is byte-for-byte unchanged — it simply
/// forwards to [`export_pdf_with_fonts`] with no injected fonts, so the discover path is taken exactly
/// as before.
pub fn export_pdf(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    opts: &PdfOptions,
) -> Result<PdfExport, String> {
    export_pdf_with_fonts(doc, fonts, opts, &[])
}

/// Like [`export_pdf`], but the caller may INJECT font faces `(family, bytes)` — the wasm/web path
/// where `std::fs` holds no fonts (issue 018). Selection policy: if `injected_fonts` is non-empty and
/// at least one face parses, that injected face backs the glyphs (**preferred over discover**); if the
/// injected bytes don't parse we fall back to `discover`; and with an EMPTY slice we go straight to
/// `discover` — i.e. the native path is unchanged. Font-family→run matching is intentionally NOT done
/// in v1 (the injected face is the single body default; a document-level mapping is a follow-up).
pub fn export_pdf_with_fonts(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    opts: &PdfOptions,
    injected_fonts: &[(String, Vec<u8>)],
) -> Result<PdfExport, String> {
    // One PageLayerTree per page from our own pipeline — the SAME IR the SVG sink replays.
    let (placed, trees) = hwp_render::render_doc_trees_with_placement(doc, fonts);
    // Injected bytes win over discover (wasm has no fs fonts); an empty slice → pure discover (native
    // path, byte-identical). A non-empty-but-unparseable injection still falls back to discover.
    let embed = if injected_fonts.is_empty() {
        EmbedFont::discover()
    } else {
        EmbedFont::from_injected(injected_fonts).or_else(EmbedFont::discover)
    };

    let mut document = Document::new();
    if let Some(title) = &opts.title {
        let mut meta = krilla::metadata::Metadata::new();
        meta = meta.title(title.clone());
        document.set_metadata(meta);
    }

    let mut replay = Vec::with_capacity(trees.len());
    let mut diagnostics = Vec::new();
    for (page_index, tree) in trees.iter().enumerate() {
        let (stats, mut page_diagnostics) =
            lower_tree_to_page(&mut document, tree, doc, embed.as_ref(), page_index);
        if !stats.is_balanced() {
            return Err(format!(
                "pdf.replay.unbalanced: page {} produced operations were silently lost",
                page_index + 1
            ));
        }
        replay.push(stats);
        diagnostics.append(&mut page_diagnostics);
    }
    // 쪽 번호를 끈 구역은 조용히 넘기지 않는다 — 그 구역 첫 쪽에 이유 코드를 남긴다. 그리지 못한 것이
    // 아니라 그리지 않기로 한 것이므로 진단(diagnostics)이 아니라 알림(notices)이다 — 인쇄 · 검증 관문은
    // 진단만 본다.
    let mut notices: Vec<PdfNotice> = placed
        .page_number_off
        .iter()
        .map(|notice| PdfNotice {
            page_index: notice.first_page,
            kind: "page-number".into(),
            code: notice.reason.code().into(),
        })
        .collect();

    let bytes = document
        .finish()
        .map_err(|e| format!("krilla finish: {e:?}"))?;
    let candidate_pdf_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let visual_evidence = visual_evidence(&placed, doc, candidate_pdf_sha256)?;
    // 칸 안에서 그리지 않은 글이 있는 쪽도 조용히 넘기지 않는다 — 쪽마다 알림 한 건(#534). 시각 증거의 같은
    // 목록에서 만들어 둘이 어긋나지 않는다.
    notices.extend(
        visual_evidence
            .pages
            .iter()
            .filter(|page| !page.clipped_cell_text.is_empty())
            .map(|page| PdfNotice {
                page_index: page.page - 1,
                kind: "cell-text-clipped".into(),
                code: "cell-text-clipped".into(),
            }),
    );
    // 그리지 않은 도형 · 글상자도 조용히 넘기지 않는다 — 쪽마다 이유별로 한 건(#542).
    notices.extend(undrawn_shape_notices(&placed));
    notices.sort_by_key(|notice| notice.page_index);
    Ok(PdfExport {
        pages: trees.len(),
        bytes,
        font_path: embed.as_ref().map(|f| f.path.clone()),
        replay,
        diagnostics,
        notices,
        visual_evidence,
    })
}

/// One `text-box` notice per page and reason for the 도형 · 글상자 the page holds but does not draw
/// (#542) — in page order, reasons in first-seen order.
fn undrawn_shape_notices(placed: &PlacedDoc) -> Vec<PdfNotice> {
    let mut out = Vec::new();
    for (page_index, page) in placed.pages.iter().enumerate() {
        let mut codes: Vec<&'static str> = Vec::new();
        for shape in &page.undrawn_shapes {
            let code = shape.reason.code();
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
        out.extend(codes.into_iter().map(|code| {
            PdfNotice {
                page_index,
                // #544 — 떠 있는 표의 보이지 않는 행은 도형 · 글상자가 아니라 표 알림이다.
                kind: if code == UndrawnShape::FloatingTableRows.code() {
                    "floating-table"
                } else if code == UndrawnShape::TableCaption.code() {
                    // #543 — 그리지 않은 표 캡션(옆 캡션 · 떠 있는 표 · 칸 안 표).
                    "table-caption"
                } else {
                    "text-box"
                }
                .into(),
                code: code.into(),
            }
        }));
    }
    out
}

/// Replay one page's paint IR onto a fresh krilla page. Paint order is preserved from the IR (fills →
/// borders → images → glyphs) so overdraw matches the SVG/own-render.
fn lower_tree_to_page(
    document: &mut Document,
    tree: &PageLayerTree,
    doc: &SemanticDoc,
    embed: Option<&EmbedFont>,
    page_index: usize,
) -> (PdfPageReplayStats, Vec<PdfCapabilityDiagnostic>) {
    let w = pt(tree.width).max(1.0);
    let h = pt(tree.height).max(1.0);
    let settings = PageSettings::from_wh(w, h).unwrap_or_else(|| PageSettings::new(default_size()));
    let mut page = document.start_page_with(settings);
    let mut surface = page.surface();
    let mut stats = PdfPageReplayStats {
        page_index,
        ..Default::default()
    };
    let mut diagnostics = Vec::new();

    for (op_index, op) in tree.ops.iter().enumerate() {
        match op {
            PaintOp::Rect { x, y, w, h, fill } => {
                paint_rect(&mut surface, *x, *y, *w, *h, *fill);
                stats.table_geometry.produced_replayed();
            }
            PaintOp::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                style,
                width,
            } => {
                paint_line(&mut surface, *x1, *y1, *x2, *y2, *color, *style, *width);
                stats.table_geometry.produced_replayed();
            }
            PaintOp::Image {
                x,
                y,
                w,
                h,
                bin_ref,
                svg,
            } => {
                if let Some(svg) = svg.as_deref() {
                    let (kind, counts) = if is_chart_svg(svg) {
                        ("chart", &mut stats.chart)
                    } else {
                        ("equation", &mut stats.equation)
                    };
                    match crate::svg_fragment::parse(svg) {
                        Ok(fragment) => {
                            paint_svg_fragment(&mut surface, *x, *y, &fragment, embed);
                            counts.produced_replayed();
                        }
                        Err(code) => {
                            paint_image(&mut surface, *x, *y, *w, *h, bin_ref, doc);
                            counts.produced_stubbed();
                            diagnostics.push(PdfCapabilityDiagnostic {
                                page_index,
                                op_index,
                                kind: kind.into(),
                                code,
                            });
                        }
                    }
                } else if paint_image(&mut surface, *x, *y, *w, *h, bin_ref, doc) {
                    stats.image.produced_replayed();
                } else {
                    stats.image.produced_stubbed();
                    diagnostics.push(PdfCapabilityDiagnostic {
                        page_index,
                        op_index,
                        kind: "image".into(),
                        code: "image.unsupported_or_missing".into(),
                    });
                }
            }
            PaintOp::Glyph {
                x,
                y,
                ch,
                size,
                color,
                bold,
                italic,
                font,
                cluster,
                scale_x,
                ink_dx,
            } => {
                // Issue 058: the IR `font` is the OFL substitute family the own-render resolved (Some(
                // "Noto Serif KR") for 명조 glyphs, `None` for 고딕/기타). `paint_glyph` routes serif-
                // classified glyphs to the embedded serif face so the PDF distinguishes 명조 from 고딕.
                // Issue 062-2: `cluster` (Some) is an 옛한글 자모 시퀀스 drawn in place of `ch` (the
                // metric proxy) — krilla shapes it with the embedded face (composes if that face carries
                // conjoining jamo; else notdef, mirroring the on-screen limitation).
                paint_glyph(
                    &mut surface,
                    *x,
                    *y,
                    *ch,
                    *size,
                    *color,
                    *bold,
                    *italic,
                    font.as_deref(),
                    cluster.as_deref(),
                    *scale_x,
                    *ink_dx,
                    embed,
                );
                if embed.is_some() || ch.is_whitespace() {
                    stats.text.produced_replayed();
                } else {
                    stats.text.produced_stubbed();
                    diagnostics.push(PdfCapabilityDiagnostic {
                        page_index,
                        op_index,
                        kind: "text".into(),
                        code: "font.unavailable".into(),
                    });
                }
            }
        }
    }

    surface.finish();
    page.finish();
    (stats, diagnostics)
}

fn is_chart_svg(svg: &str) -> bool {
    svg.contains("hwp-gen-chart") || svg.contains("hwp-ooxml-chart")
}

/// Replay one already-validated resource-free SVG fragment. Fragment coordinates are CSS px, while
/// the object origin is paint-IR HWPUNIT; both become PDF points at this boundary.
fn paint_svg_fragment(
    surface: &mut krilla::surface::Surface,
    origin_x: f64,
    origin_y: f64,
    fragment: &Fragment,
    embed: Option<&EmbedFont>,
) {
    surface.push_transform(&krilla::geom::Transform::from_translate(
        pt(origin_x),
        pt(origin_y),
    ));
    for primitive in &fragment.primitives {
        match primitive {
            SvgPrimitive::Rect { x, y, w, h, style } => {
                let Some(rect) = Rect::from_xywh(
                    px_pt(*x),
                    px_pt(*y),
                    px_pt(*w).max(0.001),
                    px_pt(*h).max(0.001),
                ) else {
                    continue;
                };
                let mut builder = PathBuilder::new();
                builder.push_rect(rect);
                if let Some(path) = builder.finish() {
                    draw_svg_path(surface, &path, style);
                }
            }
            SvgPrimitive::Line {
                x1,
                y1,
                x2,
                y2,
                style,
            } => {
                let mut builder = PathBuilder::new();
                builder.move_to(px_pt(*x1), px_pt(*y1));
                builder.line_to(px_pt(*x2), px_pt(*y2));
                if let Some(path) = builder.finish() {
                    draw_svg_path(surface, &path, style);
                }
            }
            SvgPrimitive::Path { commands, style } => {
                let mut builder = PathBuilder::new();
                for command in commands {
                    match *command {
                        PathCommand::Move(x, y) => builder.move_to(px_pt(x), px_pt(y)),
                        PathCommand::Line(x, y) => builder.line_to(px_pt(x), px_pt(y)),
                        PathCommand::Quad(x1, y1, x, y) => {
                            builder.quad_to(px_pt(x1), px_pt(y1), px_pt(x), px_pt(y));
                        }
                        PathCommand::Cubic(x1, y1, x2, y2, x, y) => builder.cubic_to(
                            px_pt(x1),
                            px_pt(y1),
                            px_pt(x2),
                            px_pt(y2),
                            px_pt(x),
                            px_pt(y),
                        ),
                        PathCommand::Close => builder.close(),
                    }
                }
                if let Some(path) = builder.finish() {
                    draw_svg_path(surface, &path, style);
                }
            }
            SvgPrimitive::Circle {
                cx,
                cy,
                rx,
                ry,
                style,
            } => {
                let path = ellipse_path(*cx, *cy, *rx, *ry);
                if let Some(path) = path {
                    draw_svg_path(surface, &path, style);
                }
            }
            SvgPrimitive::Text(text) => paint_svg_text(surface, text, embed),
        }
    }
    surface.pop();
}

fn px_pt(value: f64) -> f32 {
    value as f32 * PT_PER_PX
}

fn opacity(value: f32) -> NormalizedF32 {
    NormalizedF32::new(value).unwrap_or(NormalizedF32::ONE)
}

fn draw_svg_path(
    surface: &mut krilla::surface::Surface,
    path: &krilla::geom::Path,
    style: &SvgStyle,
) {
    surface.set_fill(style.fill.map(|color| Fill {
        paint: rgb_of(color).into(),
        opacity: opacity(style.opacity),
        rule: Default::default(),
    }));
    surface.set_stroke(style.stroke.map(|color| Stroke {
        paint: rgb_of(color).into(),
        width: px_pt(style.stroke_width).max(0.001),
        line_cap: match style.line_cap {
            SvgLineCap::Butt => KrillaLineCap::Butt,
            SvgLineCap::Round => KrillaLineCap::Round,
            SvgLineCap::Square => KrillaLineCap::Square,
        },
        line_join: match style.line_join {
            SvgLineJoin::Miter => KrillaLineJoin::Miter,
            SvgLineJoin::Round => KrillaLineJoin::Round,
            SvgLineJoin::Bevel => KrillaLineJoin::Bevel,
        },
        opacity: opacity(style.opacity),
        dash: style.dash.as_ref().map(|values| StrokeDash {
            array: values.iter().map(|value| px_pt(*value)).collect(),
            offset: 0.0,
        }),
        ..Default::default()
    }));
    surface.draw_path(path);
}

fn ellipse_path(cx: f64, cy: f64, rx: f64, ry: f64) -> Option<krilla::geom::Path> {
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    // Four cubic Beziers; kappa is the standard circle approximation constant.
    const K: f64 = 0.552_284_749_830_793_6;
    let mut builder = PathBuilder::new();
    builder.move_to(px_pt(cx + rx), px_pt(cy));
    builder.cubic_to(
        px_pt(cx + rx),
        px_pt(cy + K * ry),
        px_pt(cx + K * rx),
        px_pt(cy + ry),
        px_pt(cx),
        px_pt(cy + ry),
    );
    builder.cubic_to(
        px_pt(cx - K * rx),
        px_pt(cy + ry),
        px_pt(cx - rx),
        px_pt(cy + K * ry),
        px_pt(cx - rx),
        px_pt(cy),
    );
    builder.cubic_to(
        px_pt(cx - rx),
        px_pt(cy - K * ry),
        px_pt(cx - K * rx),
        px_pt(cy - ry),
        px_pt(cx),
        px_pt(cy - ry),
    );
    builder.cubic_to(
        px_pt(cx + K * rx),
        px_pt(cy - ry),
        px_pt(cx + rx),
        px_pt(cy - K * ry),
        px_pt(cx + rx),
        px_pt(cy),
    );
    builder.close();
    builder.finish()
}

fn paint_svg_text(
    surface: &mut krilla::surface::Surface,
    text: &TextPrimitive,
    embed: Option<&EmbedFont>,
) {
    if text.text.is_empty() {
        return;
    }
    let size = px_pt(text.size);
    let approx_width = text.text.chars().count() as f32 * size * 0.55;
    let x = px_pt(text.x)
        - match text.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => approx_width / 2.0,
            TextAnchor::End => approx_width,
        };
    let y = px_pt(text.y)
        + match text.dominant_baseline {
            DominantBaseline::Auto => 0.0,
            DominantBaseline::Central => size * 0.35,
        };

    let Some(embed) = embed else {
        // Font-less/headless fallback: preserve each character slot individually, not one opaque
        // whole-object box. The caller's page stats already expose that the font capability is absent.
        for idx in 0..text.text.chars().count() {
            let Some(rect) = Rect::from_xywh(
                x + idx as f32 * size * 0.55,
                y - size * 0.8,
                size * 0.5,
                size,
            ) else {
                continue;
            };
            let mut builder = PathBuilder::new();
            builder.push_rect(rect);
            if let Some(path) = builder.finish() {
                surface.set_fill(None);
                surface.set_stroke(Some(Stroke {
                    paint: rgb::Color::black().into(),
                    width: 0.25,
                    ..Default::default()
                }));
                surface.draw_path(&path);
            }
        }
        return;
    };

    let explicit = text.family.as_deref().and_then(|family| {
        embed
            .extra
            .iter()
            .find(|(candidate, _)| candidate.trim().eq_ignore_ascii_case(family.trim()))
            .map(|(_, font)| font)
    });
    let family_is_serif = text
        .family
        .as_deref()
        .map(|family| {
            classify(family) == FontCategory::Serif
                || family.to_ascii_lowercase().contains("serif")
                || family.to_ascii_lowercase().contains("times")
        })
        .unwrap_or(false);
    let face = if let Some(face) = explicit {
        face
    } else if family_is_serif {
        if text.bold {
            embed
                .serif_bold
                .as_ref()
                .or(embed.serif.as_ref())
                .or(embed.bold.as_ref())
                .unwrap_or(&embed.font)
        } else {
            embed.serif.as_ref().unwrap_or(&embed.font)
        }
    } else if text.bold {
        embed.bold.as_ref().unwrap_or(&embed.font)
    } else {
        &embed.font
    };

    surface.set_stroke(None);
    surface.set_fill(text.style.fill.map(|color| Fill {
        paint: rgb_of(color).into(),
        opacity: opacity(text.style.opacity),
        rule: Default::default(),
    }));
    if text.italic {
        const SLANT: f32 = 0.21;
        surface.push_transform(&krilla::geom::Transform::from_row(
            1.0,
            0.0,
            -SLANT,
            1.0,
            SLANT * y,
            0.0,
        ));
    }
    surface.draw_text(
        Point::from_xy(x, y),
        face.clone(),
        size,
        &text.text,
        false,
        TextDirection::Auto,
    );
    if text.italic {
        surface.pop();
    }
}

/// A minimal A4 size in points as a last-resort page size (only hit if width/height were non-finite).
fn default_size() -> krilla::geom::Size {
    krilla::geom::Size::from_wh(595.0, 842.0).unwrap()
}

/// `crate` `Color` → krilla RGB.
fn rgb_of(c: Color) -> rgb::Color {
    rgb::Color::new(c.r, c.g, c.b)
}

/// Paint a `Rect`: `fill = Some` → a filled box (shading); `None` → a thin black stroked outline
/// (cell/line border). Mirrors the SVG sink's stroke width — the SAME hairline weight as the per-edge
/// lines (`BORDER_HAIRLINE_PX` px → pt) so legacy-box and per-edge cells read identically.
fn paint_rect(
    surface: &mut krilla::surface::Surface,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fill: Option<Color>,
) {
    let Some(rect) = Rect::from_xywh(pt(x), pt(y), pt(w).max(0.01), pt(h).max(0.01)) else {
        return;
    };
    let mut pb = PathBuilder::new();
    pb.push_rect(rect);
    let Some(path) = pb.finish() else { return };

    match fill {
        Some(c) => {
            surface.set_stroke(None);
            surface.set_fill(Some(Fill {
                paint: rgb_of(c).into(),
                opacity: NormalizedF32::ONE,
                rule: Default::default(),
            }));
            surface.draw_path(&path);
        }
        None => {
            surface.set_fill(None);
            surface.set_stroke(Some(Stroke {
                paint: rgb::Color::black().into(),
                width: BORDER_HAIRLINE_PX * PT_PER_PX,
                ..Default::default()
            }));
            surface.draw_path(&path);
        }
    }
}

/// 1 CSS px (the unit of `PaintOp::Line.width`) @ 96 DPI = 72/96 pt = 0.75 pt.
const PT_PER_PX: f32 = 0.75;

/// Thinnest border stroke (CSS px) — the gov-doc hairline floor, shared by the legacy box stroke and
/// the per-edge/diagonal lines so both border paths print at the same weight. Mirrors the SVG sink's
/// `BORDER_HAIRLINE_PX`. At `PT_PER_PX` this is 0.375 pt (the old hand-tuned box-stroke weight).
const BORDER_HAIRLINE_PX: f32 = 0.5;

/// Paint a styled line (a cell edge or diagonal) as a stroked path. `style` maps to a dash pattern
/// (dashed/dotted) or a solid stroke (solid/double — double is a single solid line for now, matching
/// the SVG sink). `width` is in device px → scaled to pt. A `LineStyle::None` never reaches here (the
/// placer skips suppressed edges), but we guard anyway.
#[allow(clippy::too_many_arguments)]
fn paint_line(
    surface: &mut krilla::surface::Surface,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    color: Color,
    style: LineStyle,
    width: f64,
) {
    if style == LineStyle::None {
        return;
    }
    // Clamp at the shared hairline floor (in px) BEFORE the pt conversion so a 0.4px gov-doc border
    // and the legacy box stroke print at the exact same weight.
    let w = (width as f32).max(BORDER_HAIRLINE_PX) * PT_PER_PX;
    let dash = match style {
        LineStyle::Dashed => Some(StrokeDash {
            array: vec![w * 4.0, w * 3.0],
            offset: 0.0,
        }),
        LineStyle::Dotted => Some(StrokeDash {
            array: vec![w, w * 2.0],
            offset: 0.0,
        }),
        _ => None,
    };
    let mut pb = PathBuilder::new();
    pb.move_to(pt(x1), pt(y1));
    pb.line_to(pt(x2), pt(y2));
    let Some(path) = pb.finish() else { return };
    surface.set_fill(None);
    surface.set_stroke(Some(Stroke {
        paint: rgb_of(color).into(),
        width: w,
        dash,
        ..Default::default()
    }));
    surface.draw_path(&path);
}

/// Paint an embedded image box. Looks up `bin_ref` in `doc.bin_data`; PNG/JPEG bytes are embedded via
/// krilla (subset of the page). Unknown/equation/absent objects draw a light stub box (so the slot is
/// visible — never silently dropped), matching the SVG sink.
fn paint_image(
    surface: &mut krilla::surface::Surface,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    bin_ref: &str,
    doc: &SemanticDoc,
) -> bool {
    let size = match krilla::geom::Size::from_wh(pt(w).max(0.01), pt(h).max(0.01)) {
        Some(s) => s,
        None => return false,
    };

    if let Some(img) = decode_image(bin_ref, doc) {
        // krilla draws the image into a 1x1 unit box at the origin, scaled by `size`; translate so the
        // box lands at (x, y) in page points.
        surface.push_transform(&krilla::geom::Transform::from_translate(pt(x), pt(y)));
        surface.draw_image(img, size);
        surface.pop();
        true
    } else {
        // Stub box: light fill + grey outline, same intent as the SVG `#F0F0F0` placeholder.
        paint_rect(
            surface,
            x,
            y,
            w,
            h,
            Some(Color {
                r: 0xF0,
                g: 0xF0,
                b: 0xF0,
                a: 0xFF,
            }),
        );
        paint_rect(surface, x, y, w, h, None);
        false
    }
}

/// Decode a `bin_ref`'s bytes into a krilla [`Image`] if they are a supported raster (PNG/JPEG/GIF).
/// Returns `None` for OLE/equation/unknown kinds → caller draws a stub.
fn decode_image(bin_ref: &str, doc: &SemanticDoc) -> Option<krilla::image::Image> {
    if bin_ref.is_empty() {
        return None;
    }
    let bin = doc.bin_data.iter().find(|b| b.bin_ref == bin_ref)?;
    let data: krilla::Data = bin.bytes.clone().into();
    let kind = bin.kind.to_ascii_lowercase();
    match kind.as_str() {
        "png" => krilla::image::Image::from_png(data, false).ok(),
        "jpg" | "jpeg" => krilla::image::Image::from_jpeg(data, false).ok(),
        "gif" => krilla::image::Image::from_gif(data, false).ok(),
        "webp" => krilla::image::Image::from_webp(data, false).ok(),
        // krilla has no `from_bmp`, so we decode the common uncompressed BMP variants ourselves to
        // rgba8 and embed via `from_rgba8` — closing the parity gap with the SVG sink (which embeds BMP
        // as data:image/bmp for the WebView). Unsupported BMP variants fall through to the stub box.
        "bmp" => decode_bmp_image(&bin.bytes),
        // Unknown kind: sniff the magic bytes so a mislabeled raster still embeds.
        _ => sniff_image(&bin.bytes),
    }
}

/// Decode an uncompressed BMP to rgba8 and wrap it as a krilla [`Image`] (`from_rgba8`). `None` for
/// RLE/exotic/corrupt BMPs → the caller keeps the honest stub box.
fn decode_bmp_image(bytes: &[u8]) -> Option<krilla::image::Image> {
    let (rgba, w, h) = crate::bmp::decode_bmp_to_rgba8(bytes)?;
    Some(krilla::image::Image::from_rgba8(rgba, w, h))
}

/// Best-effort magic-byte sniff for a raster whose declared `kind` was unhelpful.
fn sniff_image(bytes: &[u8]) -> Option<krilla::image::Image> {
    let data: krilla::Data = bytes.to_vec().into();
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        krilla::image::Image::from_png(data, false).ok()
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        krilla::image::Image::from_jpeg(data, false).ok()
    } else if bytes.starts_with(b"GIF8") {
        krilla::image::Image::from_gif(data, false).ok()
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        krilla::image::Image::from_webp(data, false).ok()
    } else if bytes.starts_with(b"BM") {
        decode_bmp_image(bytes)
    } else {
        None
    }
}

/// Draw ☐ ☑ ☒ as lines, in the proportions of Hangul's own glyph (a Hangul PDF at 720 dpi: a 0.78 em box 0.09 em
/// from the origin, standing 0.02 em below the baseline, with a 0.04 em line). Without this the box of a form is
/// missing from the PDF: no bundled face has the characters.
fn paint_ballot_box(
    surface: &mut krilla::surface::Surface,
    x: f64,
    baseline: f64,
    ch: char,
    size: f64,
    color: Color,
) {
    let at = |dx: f64, up: f64| (pt(x + dx * size), pt(baseline - up * size));
    let mut stroke = |points: &[(f64, f64)], close: bool, width: f64| {
        let mut pb = PathBuilder::new();
        for (i, &(dx, up)) in points.iter().enumerate() {
            let (px, py) = at(dx, up);
            if i == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
        if close {
            pb.close();
        }
        let Some(path) = pb.finish() else { return };
        surface.set_fill(None);
        surface.set_stroke(Some(Stroke {
            paint: rgb_of(color).into(),
            width: pt(width * size),
            opacity: NormalizedF32::ONE,
            ..Default::default()
        }));
        surface.draw_path(&path);
    };
    // The middle of the line; its outer edge is the box above.
    let (left, right, bottom, top) = (0.11, 0.85, 0.0, 0.73);
    stroke(
        &[(left, bottom), (right, bottom), (right, top), (left, top)],
        true,
        0.04,
    );
    match ch {
        '\u{2611}' => stroke(&[(0.24, 0.40), (0.42, 0.17), (0.74, 0.62)], false, 0.07),
        '\u{2612}' => {
            stroke(&[(0.24, 0.13), (0.72, 0.60)], false, 0.06);
            stroke(&[(0.24, 0.60), (0.72, 0.13)], false, 0.06);
        }
        _ => {}
    }
}

/// Paint ONE glyph as real text at its exact baseline position. We own the x (each glyph is drawn at
/// its placed advance), so per-glyph drawing keeps the kerning faithful to our layout. When no font is
/// available, fall back to a small stub box so the glyph slot stays visible. Whitespace draws nothing.
#[allow(clippy::too_many_arguments)]
fn paint_glyph(
    surface: &mut krilla::surface::Surface,
    x: f64,
    y: f64,
    ch: char,
    size: f64,
    color: Color,
    bold: bool,
    italic: bool,
    font: Option<&str>,
    cluster: Option<&str>,
    scale_x: f64,
    ink_dx: f64,
    embed: Option<&EmbedFont>,
) {
    if ch.is_whitespace() {
        return;
    }
    match embed {
        Some(f) => {
            surface.set_stroke(None);
            surface.set_fill(Some(Fill {
                paint: rgb_of(color).into(),
                opacity: NormalizedF32::ONE,
                rule: Default::default(),
            }));
            // Issue 062-2: draw the 옛한글 자모 cluster (Some) as one shaped run; else the single `ch`.
            let mut buf = [0u8; 4];
            let s = match cluster {
                Some(c) => c,
                None => ch.encode_utf8(&mut buf),
            };
            // Face selection (issue 058): a 명조/serif glyph (IR `font` classifies Serif) draws with the
            // embedded serif face when present; else it falls through to the bold/regular gothic body
            // (pre-058 behavior). Serif+bold now prefers an injected serif-bold (이슈 6) and only falls
            // back to the serif regular when the host injected none.
            let is_serif = matches!(
                bundled_face(font, bold),
                BundledFace::Myeongjo | BundledFace::MyeongjoBold
            ) && f.serif.is_some();
            // 폰트 제공 (explicit-family embed): the own-render bypass stamps a REGISTERED family
            // verbatim — embed with exactly that face when we hold it; else the 058 serif/body route.
            // 이슈 6: a BOLD run first looks for that family's registered BOLD companion ("<family>
            // Bold") — the screen binds it at `font-weight:700`, so without this the PDF silently
            // dropped every bold header back to the regular face (CJK 합성 볼드도 없음 → 계층 소실).
            let explicit_face = |n: &str| {
                f.extra
                    .iter()
                    .find(|(fam, _)| fam.trim().eq_ignore_ascii_case(n.trim()))
                    .map(|(_, face)| face)
            };
            let explicit = font.and_then(|n| {
                let n = n.trim();
                let styled = match (bold, italic) {
                    (true, true) => explicit_face(&format!("{n} Bold Italic"))
                        .or_else(|| explicit_face(&format!("{n} Italic Bold")))
                        .map(|face| (face, true)),
                    (true, false) => explicit_face(&format!("{n} Bold")).map(|face| (face, false)),
                    (false, true) => explicit_face(&format!("{n} Italic")).map(|face| (face, true)),
                    (false, false) => None,
                };
                styled.or_else(|| explicit_face(n).map(|face| (face, false)))
            });
            let explicit_used = explicit.is_some();
            let (face, realized_italic) = if let Some((face, realized_italic)) = explicit {
                (face, realized_italic)
            } else if is_serif {
                if bold {
                    (f.serif_bold.as_ref().or(f.serif.as_ref()).unwrap(), false)
                } else {
                    (f.serif.as_ref().unwrap(), false)
                }
            } else if bold {
                (f.bold.as_ref().unwrap_or(&f.font), false)
            } else {
                (&f.font, false)
            };
            // 이슈 287 — 원문자(①②③)는 번들 얼굴에 글리프가 없어 **어드밴스만큼 빈칸**으로
            // 나갔다(텍스트 레이어에는 남아 검색은 됐다). 이 글자에 한해 전용 얼굴로 그린다.
            // 위치는 조판이 이미 정했으므로 **레이아웃은 움직이지 않는다.**
            // 고른 얼굴이 **이 글자를** 그릴 수 있는가. 블록 단위로 뭉뚱그리면 한 블록 안에서
            // 얼굴이 가진 범위가 갈릴 때 빈 네모가 나간다(실측: macOS 명조가 ㈀ 는 갖고 ㊀ 는 없다).
            let chosen_covers_enclosed = if explicit_used {
                // 명시 패밀리(폰트 제공)는 호스트가 고른 얼굴이라 커버리지를 모른다 — 보수적으로 아니오.
                false
            } else if is_serif {
                let c = &f.enclosed_cover;
                (bold && c.serif_bold.contains(&ch)) || c.serif.contains(&ch)
            } else if bold {
                let c = &f.enclosed_cover;
                c.bold.contains(&ch) || c.body.contains(&ch)
            } else {
                f.enclosed_cover.body.contains(&ch)
            };
            if cluster.is_none()
                && (BALLOT_BOXES.0..=BALLOT_BOXES.1).contains(&ch)
                && !chosen_covers_enclosed
            {
                paint_ballot_box(surface, x, y, ch, size, color);
                return;
            }
            let face = match (&f.enclosed, cluster) {
                // 클러스터(옛한글 자모 조합)는 통째로 shaping 되므로 건드리지 않는다.
                // **고른 얼굴이 이미 그릴 수 있으면 뺏지 않는다** — 뺏으면 그 문서의 서체가
                // 본문과 따로 논다(시스템 명조가 원문자를 가진 macOS 가 그 경우다).
                (Some(enclosed), None) if is_enclosed_glyph(ch) && !chosen_covers_enclosed => {
                    enclosed
                }
                _ => face,
            };
            // #638: draw at the origin `x + ink_dx` (a drawing-only pull that keeps a substituted face's
            // ink inside a narrowed slot); `scale_x` below anchors there, as in the SVG backend.
            let draw_x = if ink_dx.is_finite() { x + ink_dx } else { x };
            let (bx, by) = (pt(draw_x), pt(y));
            let has_scale_x = scale_x.is_finite() && scale_x > 0.0 && (scale_x - 1.0).abs() > 1e-6;
            let has_faux_italic = italic && !realized_italic;
            if has_scale_x {
                let sx = scale_x as f32;
                // #618: compress wider substituted glyphs horizontally about their left edge `bx`
                // (`x' = bx + sx * (x - bx) = sx * x + bx * (1 - sx)`). Pushed before the faux-italic
                // shear so oblique glyphs scale around `bx` identically to SVG's `<text transform=...>`.
                surface.push_transform(&krilla::geom::Transform::from_row(
                    sx,
                    0.0,
                    0.0,
                    1.0,
                    bx * (1.0 - sx),
                    0.0,
                ));
            }
            // Italic: NanumGothic has no italic face, so synthesize an oblique by shearing the glyph
            // about its baseline (x' = x - SLANT*y + SLANT*baseline) — ascenders lean right, the
            // baseline origin stays put. Matches the webview's font-style:italic synthesis.
            if has_faux_italic {
                const SLANT: f32 = 0.21; // ≈ 12°, the conventional faux-italic angle
                surface.push_transform(&krilla::geom::Transform::from_row(
                    1.0,
                    0.0,
                    -SLANT,
                    1.0,
                    SLANT * by,
                    0.0,
                ));
            }
            // y is the baseline in our IR; krilla's draw_text `start` is the text baseline too.
            surface.draw_text(
                Point::from_xy(bx, by),
                face.clone(),
                pt(size),
                s,
                false,
                TextDirection::Auto,
            );
            if has_faux_italic {
                surface.pop();
            }
            if has_scale_x {
                surface.pop();
            }
        }
        None => {
            // No font: outline the glyph's EM box so the layout is still inspectable.
            let baseline = y;
            let top = baseline - size * 0.8;
            paint_rect(surface, x, top, size, size, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_model::prelude::*;
    use hwp_typeset::ApproxFontMetrics;
    use std::num::NonZeroU16;

    fn para(text: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text(text.into())],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn doc_with(blocks: Vec<Block>) -> SemanticDoc {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default());
        let sec = Section {
            blocks,
            ..Default::default()
        };
        doc.sections.push(sec);
        doc
    }

    #[test]
    fn exports_valid_pdf_with_pages() {
        let doc = doc_with(vec![
            Block::Paragraph(para("한글 문서 export 테스트")),
            Block::Paragraph(para("두 번째 문단")),
        ]);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"), "valid PDF header");
        assert!(
            out.bytes.ends_with(b"%%EOF") || out.bytes.windows(5).any(|w| w == b"%%EOF"),
            "PDF has an EOF marker"
        );
        assert!(out.pages >= 1, "at least one page");
        assert!(
            out.bytes.len() > 400,
            "non-trivial PDF size, got {}",
            out.bytes.len()
        );
        assert_eq!(out.visual_evidence.schema_version, 5);
        assert_eq!(out.visual_evidence.coordinate_space, "HWPUNIT");
        assert_eq!(out.visual_evidence.pages.len(), out.pages);
        assert_eq!(
            out.visual_evidence.candidate_pdf_sha256,
            format!("{:x}", Sha256::digest(&out.bytes))
        );
        let regions = &out.visual_evidence.pages[0].regions;
        assert!(regions.iter().any(|region| region.category == "text"));
        assert!(regions
            .iter()
            .filter(|region| region.category == "text")
            .all(|region| region.paint_status == "painted"));
        assert!(regions
            .iter()
            .filter(|region| region.category == "text")
            .all(|region| region.glyph_provenance == "source-text"
                && region.placed_em_bounds_hwpunit.is_some()));
        assert_eq!(
            out.visual_evidence.pages[0].intentional_blank_text_regions,
            0
        );
        assert!(regions.iter().all(|region| {
            region.x >= 0.0
                && region.y >= 0.0
                && region.w > 0.0
                && region.h > 0.0
                && region.x + region.w <= out.visual_evidence.pages[0].width
                && region.y + region.h <= out.visual_evidence.pages[0].height
        }));
    }

    #[test]
    fn visual_evidence_separates_blank_bands_from_painted_text_with_stable_ordinals() {
        let table = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(para("table cell text"))],
                ..Default::default()
            }],
            col_widths: vec![8_000],
            ..Default::default()
        };
        let doc = doc_with(vec![
            Block::Paragraph(para(" \t\n")),
            Block::Paragraph(para("painted body")),
            Block::Table(table),
        ]);

        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let page = &out.visual_evidence.pages[0];
        assert_eq!(page.intentional_blank_text_regions, 1);
        let text_regions = page
            .regions
            .iter()
            .filter(|region| region.category == "text")
            .collect::<Vec<_>>();
        assert_eq!(text_regions.len(), 1);
        assert_eq!(text_regions[0].id, "text-0002");
        assert_eq!(text_regions[0].paint_status, "painted");
        assert_eq!(text_regions[0].glyph_provenance, "source-text");
        assert!(text_regions[0].placed_em_bounds_hwpunit.is_some());
        assert_eq!(
            page.regions
                .iter()
                .filter(|region| region.category == "table")
                .count(),
            1,
            "table-cell glyphs remain represented by the table region, not a body text region"
        );
    }

    #[test]
    fn blank_body_is_not_misclassified_by_a_page_number_decoration() {
        let mut doc = doc_with(vec![Block::Paragraph(para("\t \n"))]);
        doc.sections[0].page_number = Some(PageNumberDecoration {
            start: NonZeroU16::MIN,
            format: PageNumberFormat::Digit,
            position: PageNumberPosition::BottomCenter,
            prefix: None,
            suffix: None,
            dash: Some('-'),
        });

        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let page = &out.visual_evidence.pages[0];
        assert_eq!(page.intentional_blank_text_regions, 1);
        assert!(page.regions.iter().all(|region| region.category != "text"));
    }

    #[test]
    fn page_fragment_paint_status_uses_only_glyphs_inside_that_band() {
        let block = hwp_typeset::PlacedBlock {
            x: 100.0,
            y: 200.0,
            w: 400.0,
            h: 100.0,
            section: 0,
            block: 0,
            kind: BlockKind::Paragraph,
        };
        let glyph = |x, baseline| hwp_typeset::PlacedGlyph {
            x,
            baseline,
            ch: '가',
            size: 100.0,
            color: Color::default(),
            underline: false,
            bold: false,
            italic: false,
            font: None,
            cluster: None,
            origin: hwp_typeset::PlacedGlyphOrigin::SourceText,
            scale_x: 1.0,
            ink_dx: 0.0,
        };
        let first_fragment = hwp_typeset::PlacedPage {
            glyphs: vec![glyph(120.0, 250.0)],
            ..Default::default()
        };
        let continuation_without_text = hwp_typeset::PlacedPage {
            glyphs: vec![glyph(120.0, 350.0)],
            ..Default::default()
        };

        assert!(block_band_contains_glyph(&first_fragment, &block));
        assert!(!block_band_contains_glyph(
            &continuation_without_text,
            &block
        ));
        assert_eq!(
            paragraph_paint_status(&para(" \t\n"), &first_fragment, &block),
            Some("painted"),
            "a marker or generated glyph paints even when the source text run is blank"
        );
        assert_eq!(
            paragraph_paint_status(&para("visible"), &continuation_without_text, &block),
            Some("expected-missing")
        );
        assert_eq!(
            paragraph_paint_status(&para(" \t\n"), &continuation_without_text, &block),
            None
        );
    }

    #[test]
    fn glyph_evidence_distinguishes_source_generated_mixed_unknown_and_bounds() {
        let block = hwp_typeset::PlacedBlock {
            x: 100.0,
            y: 200.0,
            w: 400.0,
            h: 200.0,
            section: 0,
            block: 0,
            kind: BlockKind::Paragraph,
        };
        let glyph = |x, baseline, origin| hwp_typeset::PlacedGlyph {
            x,
            baseline,
            ch: '가',
            size: 100.0,
            color: Color::default(),
            underline: false,
            bold: false,
            italic: false,
            font: None,
            cluster: None,
            origin,
            scale_x: 1.0,
            ink_dx: 0.0,
        };
        let page = |glyphs| hwp_typeset::PlacedPage {
            width: 1_000.0,
            height: 2_000.0,
            glyphs,
            ..Default::default()
        };

        let source = page(vec![glyph(
            120.0,
            250.0,
            hwp_typeset::PlacedGlyphOrigin::SourceText,
        )]);
        let (provenance, bounds) = text_glyph_evidence(&source, &block);
        assert_eq!(provenance, "source-text");
        let bounds = bounds.unwrap();
        assert_eq!(
            (bounds.x, bounds.y, bounds.w, bounds.h),
            (120.0, 150.0, 100.0, 100.0)
        );

        let decoration = page(vec![glyph(
            120.0,
            250.0,
            hwp_typeset::PlacedGlyphOrigin::PageDecoration,
        )]);
        assert_eq!(
            text_glyph_evidence(&decoration, &block).0,
            "page-decoration"
        );

        let marker = page(vec![glyph(
            120.0,
            250.0,
            hwp_typeset::PlacedGlyphOrigin::GeneratedMarker,
        )]);
        assert_eq!(text_glyph_evidence(&marker, &block).0, "generated-marker");

        let unknown = page(vec![glyph(
            120.0,
            250.0,
            hwp_typeset::PlacedGlyphOrigin::Unknown,
        )]);
        assert_eq!(text_glyph_evidence(&unknown, &block).0, "unknown");

        let mixed = page(vec![
            glyph(120.0, 250.0, hwp_typeset::PlacedGlyphOrigin::SourceText),
            glyph(
                240.0,
                250.0,
                hwp_typeset::PlacedGlyphOrigin::GeneratedMarker,
            ),
        ]);
        assert_eq!(text_glyph_evidence(&mixed, &block).0, "mixed");

        let empty = page(Vec::new());
        assert_eq!(text_glyph_evidence(&empty, &block), ("unknown", None));

        let edge_block = hwp_typeset::PlacedBlock {
            x: 950.0,
            y: 0.0,
            w: 50.0,
            h: 80.0,
            ..block
        };
        let edge = page(vec![glyph(
            980.0,
            60.0,
            hwp_typeset::PlacedGlyphOrigin::SourceText,
        )]);
        let edge_bounds = text_glyph_evidence(&edge, &edge_block).1.unwrap();
        assert_eq!(
            (edge_bounds.x, edge_bounds.y, edge_bounds.w, edge_bounds.h),
            (980.0, 0.0, 20.0, 60.0),
            "aggregate EM evidence is clipped to the page without exposing the glyph"
        );
    }

    #[test]
    fn source_line_transform_is_bounded_report_only_and_fail_closed() {
        let source = SourceLineGeometry {
            vertical_pos: 200,
            height: 1_500,
            text_height: 1_200,
            baseline: 900,
            line_spacing: 300,
            column_start: 100,
            segment_width: 40_000,
        };
        let block = hwp_typeset::PlacedBlock {
            x: 1_000.0,
            y: 200.0,
            w: 40_000.0,
            h: 1_500.0,
            section: 0,
            block: 0,
            kind: BlockKind::Paragraph,
        };
        let em = PdfVisualBounds {
            x: 1_100.0,
            y: 0.0,
            w: 1_200.0,
            h: 1_100.0,
        };
        let mut paragraph = para("visible");
        paragraph.source_line_geometry = vec![source];

        let exact = source_line_transform(&paragraph, &block, "source-text", Some(em));
        assert_eq!(exact.status, "single-line");
        assert_eq!(exact.axis_class, "exact");
        assert_eq!(exact.source.unwrap().segment_width, 40_000);
        assert_eq!(exact.delta.unwrap().band_y_minus_source_vertical_pos, 0.0);

        let horizontal = source_line_transform(
            &paragraph,
            &block,
            "source-text",
            Some(PdfVisualBounds { x: 1_200.0, ..em }),
        );
        assert_eq!(horizontal.axis_class, "horizontal-only");

        paragraph.source_line_geometry.push(source);
        assert_eq!(
            source_line_transform(&paragraph, &block, "source-text", Some(em)).status,
            "multi-line-ambiguous"
        );
        paragraph.source_line_geometry.clear();
        assert_eq!(
            source_line_transform(&paragraph, &block, "source-text", Some(em)).status,
            "missing"
        );
        paragraph.source_line_geometry.push(source);
        paragraph.dirty.mark();
        assert_eq!(
            source_line_transform(&paragraph, &block, "source-text", Some(em)).status,
            "edited"
        );
        paragraph.dirty = Dirty::default();
        assert_eq!(
            source_line_transform(&paragraph, &block, "generated-marker", Some(em)).status,
            "non-source-text"
        );
        assert_eq!(
            source_line_transform(&paragraph, &block, "source-text", None).status,
            "missing-placement"
        );
        assert_eq!(
            source_line_transform(
                &paragraph,
                &hwp_typeset::PlacedBlock {
                    y: f64::NAN,
                    ..block
                },
                "source-text",
                Some(em),
            )
            .status,
            "non-finite-placement"
        );
    }

    #[test]
    fn diagnostic_source_line_geometry_cannot_change_pdf_bytes() {
        let baseline = doc_with(vec![Block::Paragraph(para("same layout and paint"))]);
        let mut diagnostic = baseline.clone();
        let Block::Paragraph(paragraph) = &mut diagnostic.sections[0].blocks[0] else {
            unreachable!()
        };
        paragraph.source_line_geometry = vec![SourceLineGeometry {
            vertical_pos: 100,
            height: 1_500,
            text_height: 1_200,
            baseline: 900,
            line_spacing: 300,
            column_start: 0,
            segment_width: 40_000,
        }];

        let baseline_pdf =
            export_pdf(&baseline, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let diagnostic_pdf =
            export_pdf(&diagnostic, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert_eq!(baseline_pdf.bytes, diagnostic_pdf.bytes);
        assert_eq!(baseline_pdf.pages, diagnostic_pdf.pages);
        assert_eq!(
            baseline_pdf.visual_evidence.pages[0].regions[0]
                .source_line_transform
                .status,
            "missing"
        );
        assert_eq!(
            diagnostic_pdf.visual_evidence.pages[0].regions[0]
                .source_line_transform
                .status,
            "single-line"
        );
    }

    #[test]
    fn clipped_visual_region_keeps_paint_status_and_bounded_geometry() {
        let mut regions = Vec::new();
        let mut counters = [0usize; 4];

        push_visual_region(
            &mut regions,
            &mut counters,
            0,
            "text",
            VisualRegionClassification {
                paint_status: "painted",
                glyph_provenance: "source-text",
                placed_em_bounds_hwpunit: None,
                source_line_transform: PdfSourceLineTransform::unavailable("missing-placement"),
            },
            (100.0, 200.0),
            (-10.0, 180.0, 50.0, 40.0),
        )
        .unwrap();

        assert_eq!(regions.len(), 1);
        let region = &regions[0];
        assert_eq!(region.id, "text-0001");
        assert_eq!(region.paint_status, "painted");
        assert_eq!(
            (region.x, region.y, region.w, region.h),
            (0.0, 180.0, 40.0, 20.0)
        );
        assert!(region.clipped);
    }

    #[test]
    fn column_separator_replays_from_the_same_paint_tree_in_pdf() {
        let mut paragraph = para("왼쪽 단");
        paragraph.column_layout_before = Some(ColumnLayout {
            widths: vec![20_000, 20_000],
            gaps: vec![2_000],
            separator: Some(ColumnSeparator {
                color: Color {
                    r: 12,
                    g: 34,
                    b: 56,
                    a: 255,
                },
                style: LineStyle::Dashed,
                width_px: 0.5,
            }),
            ..ColumnLayout::default()
        });
        let doc = doc_with(vec![Block::Paragraph(paragraph)]);

        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert_eq!(out.pages, 1);
        assert_eq!(out.replay[0].table_geometry.produced, 1);
        assert_eq!(out.replay[0].table_geometry.replayed, 1);
        assert_eq!(out.replay[0].table_geometry.stubbed, 0);
    }

    #[test]
    fn page_number_decoration_replays_as_text_from_the_shared_paint_tree() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .expect("vendored NanumGothic present for the test");
        let injected = vec![("Nanum Gothic".to_string(), bytes)];
        let plain = doc_with(vec![Block::Paragraph(para("본문"))]);
        let mut numbered = plain.clone();
        numbered.sections[0].page_number = Some(PageNumberDecoration {
            start: std::num::NonZeroU16::new(7).unwrap(),
            format: PageNumberFormat::Digit,
            position: PageNumberPosition::BottomCenter,
            prefix: Some('['),
            suffix: Some(']'),
            dash: Some('-'),
        });

        let plain_out = export_pdf_with_fonts(
            &plain,
            &ApproxFontMetrics,
            &PdfOptions::default(),
            &injected,
        )
        .unwrap();
        let numbered_out = export_pdf_with_fonts(
            &numbered,
            &ApproxFontMetrics,
            &PdfOptions::default(),
            &injected,
        )
        .unwrap();

        assert_eq!(numbered_out.pages, plain_out.pages);
        assert_eq!(
            numbered_out.replay[0].text.produced,
            plain_out.replay[0].text.produced + 7,
            "\"- [7] -\" is seven shared PaintOp::Glyph operations (the side gaps are spaces)"
        );
        assert!(
            numbered_out.notices.is_empty() && numbered_out.diagnostics.is_empty(),
            "a numbered section leaves no page-number notice"
        );
        assert_eq!(
            numbered_out.replay[0].text.produced,
            numbered_out.replay[0].text.replayed
        );
        assert_eq!(numbered_out.replay[0].text.stubbed, 0);
    }

    /// 쪽 번호를 끈 구역은 알림(notices)으로 남는다 — 조용히 넘기지 않되, 그리지 못한 개체가 아니므로
    /// 진단(diagnostics)에는 넣지 않는다(인쇄 · 검증 관문은 진단만 본다).
    #[test]
    fn a_turned_off_page_number_is_reported_as_a_notice_not_a_diagnostic() {
        let mut doc = doc_with(vec![Block::Paragraph(para("본문"))]);
        doc.sections[0].page_number_off = Some(PageNumberOff::OutsideBody);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert_eq!(
            out.notices,
            vec![PdfNotice {
                page_index: 0,
                kind: "page-number".into(),
                code: "page-number.outside-body".into(),
            }]
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    }

    /// #534 / #613 — 정확값 고정 높이 칸(`geometry_edited` 또는 저장 줄 범위가 있는 표)에서 그리지 않은 글은
    /// 시각 증거 v5 와 알림으로 남는다(진단은 아니다). 글 · 칸 주소는 싣지 않는다. 저장 줄 없는 미편집
    /// `noAdjust="1"` 표는 바닥값으로 행이 자라므로 `clipped_cell_text` 가 0 이다.
    #[test]
    fn clipped_cell_text_is_reported_in_evidence_and_notices() {
        let table = |text: &str, geometry_edited: bool| Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(para(text))],
                ..Default::default()
            }],
            col_widths: vec![8_000],
            row_heights: vec![1_000],
            fixed_row_heights: true,
            geometry_edited,
            ..Default::default()
        };
        let clipped = doc_with(vec![Block::Table(table(
            "잘림가\n잘림나\n잘림다\n잘림라\n잘림마\n잘림바",
            true,
        ))]);
        let out = export_pdf(&clipped, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert_eq!(out.visual_evidence.schema_version, 5);
        let page = &out.visual_evidence.pages[0];
        assert_eq!(page.clipped_cell_text.len(), 1);
        assert!(page.clipped_cell_text[0].hidden_lines > 0);
        let evidence = format!("{:?}", out.visual_evidence);
        assert!(!evidence.contains("잘림"), "no text in the evidence");
        let cell = format!("{:?}", page.clipped_cell_text[0]);
        assert!(
            !cell.contains("row") && !cell.contains("col"),
            "no cell address: {cell}"
        );
        assert_eq!(
            out.notices,
            vec![PdfNotice {
                page_index: 0,
                kind: "cell-text-clipped".into(),
                code: "cell-text-clipped".into(),
            }]
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

        // #613: 저장 줄 없는 미편집 `noAdjust="1"` 표는 행이 내용만큼 자라 잘림 증거·알림이 0 이다.
        let grown = doc_with(vec![Block::Table(table(
            "잘림가\n잘림나\n잘림다\n잘림라\n잘림마\n잘림바",
            false,
        ))]);
        let out_grown = export_pdf(&grown, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert!(out_grown.visual_evidence.pages[0]
            .clipped_cell_text
            .is_empty());
        assert!(out_grown.notices.is_empty(), "{:?}", out_grown.notices);

        // 쪽 크기가 0 · 음수인 문서(깨졌거나 일부러 만든 파일)는 패닉하지 않고 신호 없이 끝난다.
        for width in [0, -59_528] {
            let mut broken = clipped.clone();
            broken.sections[0].page.width = width;
            let out = export_pdf(&broken, &ApproxFontMetrics, &PdfOptions::default())
                .expect("a non-positive page box exports without panicking");
            assert!(
                out.visual_evidence
                    .pages
                    .iter()
                    .all(|page| page.clipped_cell_text.is_empty()),
                "width {width}"
            );
            assert!(out.notices.iter().all(|n| n.kind != "cell-text-clipped"));
        }

        let fits = doc_with(vec![Block::Table(table("한 줄", true))]);
        let out = export_pdf(&fits, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert!(out.visual_evidence.pages[0].clipped_cell_text.is_empty());
        assert!(out.notices.is_empty(), "{:?}", out.notices);
    }

    #[test]
    fn empty_doc_still_makes_a_pdf() {
        let doc = doc_with(vec![Block::Paragraph(para(""))]);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"));
        assert!(out.pages >= 1);
    }

    /// #102: a generated chart on the `PaintOp::Image.svg` channel is replayed as PDF vectors, never
    /// silently degraded to the old whole-object placeholder.
    #[test]
    fn exports_a_doc_with_a_generated_chart_without_panicking() {
        let mut chart_para = Paragraph::default();
        chart_para.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Chart(ChartRef {
                width: 30000,
                height: 19500,
                treat_as_char: true,
                rendered_svg: Some(
                    "<g class=\"hwp-gen-chart\"><rect x=\"0\" y=\"0\" width=\"10\" height=\"10\"/></g>"
                        .into(),
                ),
            })],
            ..Default::default()
        });
        let doc = doc_with(vec![
            Block::Paragraph(para("차트 문서")),
            Block::Paragraph(chart_para),
        ]);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"), "valid PDF header");
        assert!(out.pages >= 1, "the chart box is laid out on a page");
        let chart = out
            .replay
            .iter()
            .map(|page| &page.chart)
            .find(|c| c.produced > 0)
            .unwrap();
        assert_eq!(chart.produced, chart.replayed);
        assert_eq!(chart.stubbed, 0);
        assert!(out.diagnostics.iter().all(|d| d.kind != "chart"));
        assert!(out
            .visual_evidence
            .pages
            .iter()
            .flat_map(|page| &page.regions)
            .any(|region| region.category == "object"));
    }

    #[test]
    fn equation_svg_replays_and_unsupported_svg_has_explicit_diagnostic() {
        let equation_para = |svg: &str| {
            let mut paragraph = Paragraph::default();
            paragraph.runs.push(Run {
                char_shape: 0,
                content: vec![Inline::Equation(EquationRef {
                    script: "x over 2".into(),
                    font: "HYhwpEQ".into(),
                    base_unit: 1000,
                    baseline: 0,
                    color: Color {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 255,
                    },
                    width: 3000,
                    height: 1500,
                    treat_as_char: true,
                    version: "Equation Version 60".into(),
                    rendered_svg: Some(svg.into()),
                })],
                ..Default::default()
            });
            paragraph
        };

        let good = doc_with(vec![Block::Paragraph(equation_para(
            r##"<g><text x="1" y="12" font-size="12" fill="#000">x</text><line x1="0" y1="14" x2="12" y2="14" stroke="#000"/></g>"##,
        ))]);
        let out = export_pdf(&good, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let equation = out
            .replay
            .iter()
            .map(|page| &page.equation)
            .find(|counts| counts.produced > 0)
            .expect("equation PaintOp is produced");
        assert_eq!(equation.produced, equation.replayed);
        assert_eq!(equation.stubbed, 0);

        let bad = doc_with(vec![Block::Paragraph(equation_para(
            "<foreignObject><div>network-capable content</div></foreignObject>",
        ))]);
        let out = export_pdf(&bad, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let equation = out
            .replay
            .iter()
            .map(|page| &page.equation)
            .find(|counts| counts.produced > 0)
            .expect("equation PaintOp is produced");
        assert_eq!(equation.stubbed, 1, "unsupported SVG gets a visible stub");
        assert!(out.diagnostics.iter().any(|diagnostic| {
            diagnostic.kind == "equation"
                && diagnostic.code == "svg.element.unsupported:foreignobject"
        }));
    }

    #[test]
    fn public_hwpx_equation_fixture_replays_through_the_production_engine() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpxlib_corpus/reader_writer/SimpleEquation.hwpx"
        ))
        .expect("public HWPX fixture is tracked");
        let doc =
            hwp_core::Engine::open(&bytes).expect("production HWPX parser/enrichment opens it");
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let produced: usize = out.replay.iter().map(|page| page.equation.produced).sum();
        let replayed: usize = out.replay.iter().map(|page| page.equation.replayed).sum();
        let stubbed: usize = out.replay.iter().map(|page| page.equation.stubbed).sum();
        assert!(produced > 0, "fixture must exercise the equation SVG lane");
        assert_eq!(produced, replayed);
        assert_eq!(stubbed, 0, "public HWPX equations are vectors, not boxes");
        assert!(out.diagnostics.iter().all(|d| d.kind != "equation"));
    }

    #[test]
    fn replay_accounting_covers_text_table_geometry_and_raster_image() {
        let table = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(para("셀"))],
                ..Default::default()
            }],
            col_widths: vec![8000],
            ..Default::default()
        };
        let mut image_paragraph = Paragraph::default();
        image_paragraph.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Image(ImageRef {
                bin_ref: "bmp-accounting".into(),
                width: 1500,
                height: 1500,
                treat_as_char: true,
                source_xml: None,
            })],
            ..Default::default()
        });
        let mut doc = doc_with(vec![
            Block::Paragraph(para("본문")),
            Block::Table(table),
            Block::Paragraph(image_paragraph),
        ]);
        doc.bin_data.push(BinData {
            bin_ref: "bmp-accounting".into(),
            bytes: tiny_bmp(),
            kind: "bmp".into(),
        });

        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let sum = |pick: fn(&PdfPageReplayStats) -> &PdfReplayCounts| -> PdfReplayCounts {
            out.replay
                .iter()
                .fold(PdfReplayCounts::default(), |mut acc, page| {
                    let counts = pick(page);
                    acc.produced += counts.produced;
                    acc.replayed += counts.replayed;
                    acc.stubbed += counts.stubbed;
                    acc
                })
        };
        for counts in [
            sum(|page| &page.text),
            sum(|page| &page.table_geometry),
            sum(|page| &page.image),
        ] {
            assert!(counts.produced > 0, "lane must be exercised");
            assert_eq!(counts.produced, counts.replayed + counts.stubbed);
        }
        assert_eq!(sum(|page| &page.image).stubbed, 0, "BMP is a real replay");
    }

    #[test]
    fn title_metadata_is_accepted() {
        let doc = doc_with(vec![Block::Paragraph(para("제목"))]);
        let opts = PdfOptions {
            title: Some("My Doc".into()),
        };
        let out = export_pdf(&doc, &ApproxFontMetrics, &opts).unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn unit_conversion_is_72pt_per_inch() {
        // 7200 HWPUNIT = 1 inch = 72 pt.
        assert!((pt(7200.0) - 72.0).abs() < 1e-3);
        assert!((pt(100.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn glyph_color_maps_to_krilla_rgb_not_black() {
        // The PDF glyph path fills with `rgb_of(color)` — confirm a per-run color (not black) is what
        // flows to krilla. (krilla compresses the content stream, so we assert the conversion, which
        // is the load-bearing step: the run's CharShape.text_color reaches the fill paint.)
        let blue = Color {
            r: 0,
            g: 0,
            b: 0xFF,
            a: 0xFF,
        };
        let c = rgb_of(blue);
        // krilla rgb::Color is constructed from the same 8-bit channels — round-trip via a fresh ctor.
        assert_eq!(
            c,
            rgb::Color::new(0, 0, 0xFF),
            "blue run maps to krilla blue, not black"
        );
        assert_ne!(
            c,
            rgb::Color::black(),
            "color is not forced to black on the PDF path"
        );
    }

    #[test]
    fn injected_font_is_preferred_over_discover() {
        // Inject the vendored NanumGothic bytes; the export must embed the INJECTED face (font_path
        // "injected:…"), proving bytes thread through to krilla instead of the fs-discovered face.
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .expect("vendored NanumGothic present for the test");
        let doc = doc_with(vec![Block::Paragraph(para("한글 주입 폰트"))]);
        let injected = vec![("Nanum Gothic".to_string(), bytes)];
        let out =
            export_pdf_with_fonts(&doc, &ApproxFontMetrics, &PdfOptions::default(), &injected)
                .unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"));
        assert_eq!(
            out.font_path.as_deref(),
            Some("injected:Nanum Gothic"),
            "injected face is preferred over discover"
        );
    }

    #[test]
    fn injected_serif_family_populates_the_serif_slot_and_keeps_gothic_body() {
        // Issue 058: injecting a gothic body + a serif-named face must (1) keep the gothic as the BODY
        // (first face → also backs metrics) and (2) load the serif-named face into the serif slot, so
        // 명조 glyphs (IR font = the serif substitute) draw with it. Bytes are the vendored NanumGothic
        // for both — routing is by family NAME (classify), not the bytes.
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .expect("vendored NanumGothic present for the test");
        let injected = vec![
            ("Nanum Gothic".to_string(), bytes.clone()),
            ("Nanum Myeongjo".to_string(), bytes.clone()),
        ];
        let embed = EmbedFont::from_injected(&injected).expect("body face parses");
        assert_eq!(
            embed.path, "injected:Nanum Gothic",
            "the gothic body is the first (metric-backing) face"
        );
        assert!(
            embed.serif.is_some(),
            "the serif-named injection populates the serif slot"
        );
        // A serif-only injection still yields a valid body (serif doubles as body).
        let serif_only = vec![("Nanum Myeongjo".to_string(), bytes)];
        let e2 = EmbedFont::from_injected(&serif_only).expect("serif-only still gives a body");
        assert!(e2.serif.is_some());
    }

    /// 이슈 6 (화면 == PDF): the host registers `<family> Bold` companions (the screen binds them at
    /// `font-weight:700`). They must land in the BOLD slots without stealing the body/serif regular
    /// slots — otherwise the whole document would draw bold, or the gothic body would become 명조.
    #[test]
    fn injected_bold_companions_fill_the_bold_slots_only() {
        let gothic = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .expect("vendored NanumGothic present for the test");
        let gothic_bold = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Bold.ttf"
        ))
        .expect("vendored NanumGothic-Bold present for the test");
        let myeongjo = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Regular.ttf"
        ))
        .expect("vendored NanumMyeongjo present for the test");
        let myeongjo_bold = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Bold.ttf"
        ))
        .expect("vendored NanumMyeongjo-Bold present for the test");
        // The EXACT order the workspace registers in: gothic body first (it backs the metrics), then
        // its bold, then the serif substitute + its bold.
        let injected = vec![
            ("Nanum Gothic".to_string(), gothic),
            ("Nanum Gothic Bold".to_string(), gothic_bold),
            ("Nanum Myeongjo".to_string(), myeongjo),
            ("Nanum Myeongjo Bold".to_string(), myeongjo_bold),
        ];
        let embed = EmbedFont::from_injected(&injected).expect("body face parses");
        assert_eq!(
            embed.path, "injected:Nanum Gothic",
            "the gothic REGULAR stays the body (metric-backing) face"
        );
        assert!(embed.bold.is_some(), "the gothic bold fills the bold slot");
        assert!(
            embed.serif.is_some(),
            "the serif regular fills the serif slot"
        );
        assert!(
            embed.serif_bold.is_some(),
            "the serif bold fills the serif-bold slot (was silently dropped to serif regular)"
        );
        assert_eq!(
            embed.extra.len(),
            4,
            "every injected face is kept by family"
        );
        // A serif-bold registered FIRST must not hijack the gothic bold slot.
        let reordered = vec![
            ("Nanum Myeongjo Bold".to_string(), injected[3].1.clone()),
            ("Nanum Gothic".to_string(), injected[0].1.clone()),
            ("Nanum Gothic Bold".to_string(), injected[1].1.clone()),
        ];
        let e2 = EmbedFont::from_injected(&reordered).expect("body parses");
        assert_eq!(
            e2.path, "injected:Nanum Gothic",
            "a leading serif-bold never becomes the body"
        );
        assert!(e2.bold.is_some() && e2.serif_bold.is_some());
    }

    /// 이슈 6: a document with BOLD runs must still export (the bold/serif-bold routing is exercised),
    /// and injecting bold companions must not change the page count (display-only — 게이트 불변).
    #[test]
    fn bold_runs_export_with_injected_bold_companions() {
        let gothic = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .unwrap();
        let gothic_bold = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Bold.ttf"
        ))
        .unwrap();
        let mut doc = doc_with(vec![Block::Paragraph(para("굵은 제목 Bold Title"))]);
        doc.char_shapes[0] = CharShape {
            bold: true,
            ..Default::default()
        };
        let plain =
            export_pdf_with_fonts(&doc, &ApproxFontMetrics, &PdfOptions::default(), &[]).unwrap();
        let injected = vec![
            ("Nanum Gothic".to_string(), gothic),
            ("Nanum Gothic Bold".to_string(), gothic_bold),
        ];
        let out =
            export_pdf_with_fonts(&doc, &ApproxFontMetrics, &PdfOptions::default(), &injected)
                .unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"));
        assert_eq!(
            out.pages, plain.pages,
            "bold companions are DISPLAY only — pagination is unchanged"
        );
    }

    #[test]
    fn empty_injection_falls_back_to_discover_unchanged() {
        // An empty injection slice takes the pure-discover path — `export_pdf` and
        // `export_pdf_with_fonts(.., &[])` must produce byte-identical output (native path unchanged).
        let doc = doc_with(vec![Block::Paragraph(para("동일성 확인"))]);
        let a = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let b =
            export_pdf_with_fonts(&doc, &ApproxFontMetrics, &PdfOptions::default(), &[]).unwrap();
        assert_eq!(
            a.bytes, b.bytes,
            "empty injection == discover, byte-identical"
        );
        assert_eq!(a.font_path, b.font_path);
    }

    /// A minimal 1x1 24bpp BMP (bottom-up, BI_RGB) with a single red pixel.
    fn tiny_bmp() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"BM");
        v.extend_from_slice(&(54u32 + 4).to_le_bytes()); // file size (1px padded to 4 bytes)
        v.extend_from_slice(&0u32.to_le_bytes()); // reserved
        v.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
        v.extend_from_slice(&40u32.to_le_bytes()); // DIB header size
        v.extend_from_slice(&1i32.to_le_bytes()); // width
        v.extend_from_slice(&1i32.to_le_bytes()); // height
        v.extend_from_slice(&1u16.to_le_bytes()); // planes
        v.extend_from_slice(&24u16.to_le_bytes()); // bpp
        v.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        v.extend_from_slice(&0u32.to_le_bytes()); // image size
        v.extend_from_slice(&2835i32.to_le_bytes());
        v.extend_from_slice(&2835i32.to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes()); // clr used
        v.extend_from_slice(&0u32.to_le_bytes()); // clr important
        v.extend_from_slice(&[0, 0, 255, 0]); // one BGR pixel (red) + 1 pad byte
        v
    }

    #[test]
    fn bmp_bin_decodes_to_a_real_image_not_stub() {
        // Issue [5]: a BMP `BinData` must decode to a krilla Image via our own decoder (no `from_bmp`),
        // so the PDF embeds a real XObject instead of the pre-fix empty stub box.
        let mut doc = doc_with(vec![Block::Paragraph(para("bmp"))]);
        doc.bin_data.push(BinData {
            bin_ref: "image1".into(),
            bytes: tiny_bmp(),
            kind: "bmp".into(),
        });
        assert!(
            decode_image("image1", &doc).is_some(),
            "a BMP decodes to a real image (not a stub)"
        );
    }

    #[test]
    fn corrupt_bmp_falls_back_to_stub() {
        // A truncated/garbage BMP declines decoding → `None`, so the caller keeps the honest stub box.
        let mut doc = doc_with(vec![Block::Paragraph(para("bmp"))]);
        doc.bin_data.push(BinData {
            bin_ref: "image1".into(),
            bytes: b"BMcorrupt".to_vec(),
            kind: "bmp".into(),
        });
        assert!(
            decode_image("image1", &doc).is_none(),
            "a corrupt BMP declines → stub fallback"
        );
    }

    #[test]
    fn mislabeled_bmp_is_sniffed_and_embedded() {
        // A BMP mislabeled with an unknown `kind` still embeds via magic-byte sniffing.
        let mut doc = doc_with(vec![Block::Paragraph(para("bmp"))]);
        doc.bin_data.push(BinData {
            bin_ref: "image1".into(),
            bytes: tiny_bmp(),
            kind: "dat".into(),
        });
        assert!(
            decode_image("image1", &doc).is_some(),
            "a mislabeled BMP is sniffed and embedded"
        );
    }

    #[test]
    fn blue_run_exports_a_pdf_without_panicking() {
        // End-to-end: a blue paragraph must export (glyph path is exercised with a non-black fill).
        let mut doc = doc_with(vec![Block::Paragraph(para("파란 글씨"))]);
        doc.char_shapes[0] = CharShape {
            text_color: Color {
                r: 0,
                g: 0,
                b: 0xFF,
                a: 0xFF,
            },
            ..Default::default()
        };
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert!(out.bytes.starts_with(b"%PDF-"));
        assert!(out.pages >= 1);
    }

    /// 이슈 287 — 폴백이 맡는 범위. 넓히면 그릴 수 있던 얼굴에서 글리프를 뺏고,
    /// 좁히면 빈칸이 남는다. 서브셋에 실제로 든 블록과 같아야 한다.
    #[test]
    fn enclosed_range_matches_the_subset() {
        for ch in ['①', '⑳', '⑴', '⒜', 'Ⓐ', 'ⓩ', '❶', '❿', '㉠', '㈀'] {
            assert!(is_enclosed_glyph(ch), "폴백이 맡아야 한다: {ch}");
        }
        // 본문 글자를 뺏으면 서체가 따로 논다.
        assert!(!is_enclosed_glyph('가'));
        assert!(!is_enclosed_glyph('A'));
        assert!(!is_enclosed_glyph('※'));
    }

    /// **#253 의 전제를 고정한다**: 번들 한글 얼굴은 원문자를 못 그린다.
    ///
    /// 이 단언이 빨개지면 번들 폰트가 바뀐 것이고, 그때는 폴백이 필요 없어졌을 수도 있다.
    /// 조용히 지나가면 "왜 폴백이 있는지" 를 아무도 모르게 된다.
    #[test]
    fn bundled_korean_faces_lack_enclosed_glyphs() {
        for name in [
            "NanumGothic-Regular.ttf",
            "NanumGothic-Bold.ttf",
            "NanumMyeongjo-Regular.ttf",
            "NanumMyeongjo-Bold.ttf",
        ] {
            let path = format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
            let Ok(bytes) = std::fs::read(&path) else {
                continue; // 폰트가 없는 체크아웃에서는 건너뛴다
            };
            let cover = enclosed_coverage(&bytes, 0);
            // 전제는 "하나도 없다" 가 아니다 — 번들 명조는 한글 원문자 `㉠` 를 **가지고 있다**.
            // #253 이 보고한 것은 **숫자/영문 원문자**이고, 그게 없다는 사실이 폴백의 근거다.
            for ch in ['①', '⑳', '⒜', 'Ⓐ', '❶', '❿'] {
                assert!(
                    !cover.contains(&ch),
                    "{name} 이 {ch} 를 그릴 수 있게 됐다 — 폴백이 아직 필요한지 다시 보라"
                );
            }
        }
    }

    /// 번들 폴백 얼굴은 **맡은 범위를 전부** 그릴 수 있어야 한다.
    #[test]
    fn bundled_fallback_covers_what_it_claims() {
        let (path, index) = ENCLOSED_FONT_CANDIDATES[0];
        let Ok(bytes) = std::fs::read(path) else {
            return; // 폰트가 없는 체크아웃
        };
        let cover = enclosed_coverage(&bytes, index);
        let want: Vec<char> = ENCLOSED_RANGES
            .iter()
            .flat_map(|&(lo, hi)| (lo as u32..=hi as u32).filter_map(char::from_u32))
            .collect();
        let missing: Vec<char> = want
            .iter()
            .copied()
            .filter(|c| !cover.contains(c))
            .collect();
        // 유니코드에 미할당인 자리는 폰트에도 없다 — 대표 글자들만 못 박는다.
        for ch in [
            '①', '⑳', '⒜', 'Ⓐ', '❶', '❿', '㈀', '㈎', '㉠', '㉮', '㊀', '㋀',
        ] {
            assert!(cover.contains(&ch), "폴백 얼굴이 {ch} 를 못 그린다");
        }
        assert!(
            missing.len() * 10 < want.len(),
            "폴백 얼굴이 맡은 범위의 대부분을 못 그린다 ({}/{} 결손)",
            missing.len(),
            want.len()
        );
    }

    /// #542 — 그리지 않은 도형은 쪽마다 이유별로 `text-box` 알림 한 건이다(같은 쪽 묶음 개체 둘 → 한 건). 진단은
    /// 아니고, 그린 `rect` 는 알림이 없다.
    #[test]
    fn undrawn_shapes_are_text_box_notices_once_per_page_and_reason() {
        let shape = |kind: ShapeKind, tac: bool| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![
                        Inline::Text(String::new()),
                        Inline::Shape(ShapeRef {
                            kind,
                            width: 5_000,
                            height: 2_000,
                            treat_as_char: tac,
                            line_color: Some(Color::default()),
                            line_width: 33,
                            ..Default::default()
                        }),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let doc = doc_with(vec![
            shape(ShapeKind::Container, true),
            shape(ShapeKind::Container, true),
            shape(ShapeKind::Rect, false),
            shape(ShapeKind::Rect, true),
        ]);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        let notice = |code: &str| PdfNotice {
            page_index: 0,
            kind: "text-box".into(),
            code: code.into(),
        };
        assert_eq!(
            out.notices,
            vec![
                notice("group-not-drawn"),
                notice("floating-shape-not-drawn")
            ]
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    }

    /// #544 — 다음 쪽이 없어 그리지 못한 떠 있는 표의 행은 `floating-table` 알림 한 건이다(`text-box` 가 아니다).
    #[test]
    fn floating_table_rows_with_no_page_left_are_a_floating_table_notice() {
        let row = |r: usize| Cell {
            row: r,
            col: 0,
            ..Default::default()
        };
        let table = Table {
            rows: 4,
            cols: 1,
            cells: (0..4).map(row).collect(),
            col_widths: vec![20_000],
            row_heights: vec![30_000; 4],
            fixed_row_heights: true,
            float_placement: Some(TableFloat {
                text_wrap: "IN_FRONT_OF_TEXT".into(),
                vert_rel_to: "PARA".into(),
                horz_rel_to: "COLUMN".into(),
                vert_align: "TOP".into(),
                horz_align: "LEFT".into(),
                ..Default::default()
            }),
            treat_as_char: Some(false),
            ..Default::default()
        };
        let host = Paragraph {
            is_table_anchor: true,
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text(String::new())],
                ..Default::default()
            }],
            ..Default::default()
        };
        let doc = doc_with(vec![Block::Paragraph(host), Block::Table(table)]);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert_eq!(out.pages, 1);
        assert_eq!(
            out.notices,
            vec![PdfNotice {
                page_index: 0,
                kind: "floating-table".into(),
                code: "floating-table-rows-not-drawn".into(),
            }]
        );
    }

    /// #543 — 옆(왼쪽) 캡션은 그리지 않고 `table-caption` 알림 한 건이다.
    #[test]
    fn a_side_caption_is_a_table_caption_notice() {
        let table = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell::default()],
            col_widths: vec![20_000],
            row_heights: vec![3_000],
            fixed_row_heights: true,
            caption: Some(TableCaption {
                position: TableCaptionPosition::Left,
                blocks: vec![Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        char_shape: 0,
                        content: vec![Inline::Text("옆".into())],
                        ..Default::default()
                    }],
                    ..Default::default()
                })],
                width: 5_000,
                ..Default::default()
            }),
            ..Default::default()
        };
        let doc = doc_with(vec![Block::Table(table)]);
        let out = export_pdf(&doc, &ApproxFontMetrics, &PdfOptions::default()).unwrap();
        assert_eq!(
            out.notices,
            vec![PdfNotice {
                page_index: 0,
                kind: "table-caption".into(),
                code: "table-caption-not-drawn".into(),
            }]
        );
    }

    /// #618 — `PaintOp::Glyph.scale_x != 1.0` 이면 PDF 내용 스트림에 글자 왼쪽 x 기준 가로 스케일
    /// 행렬(`sx 0 0 -1 tx H cm`)이 들어가고, `scale_x == 1.0` 이면 추가 변환 없이 이전과 바이트 동일하다.
    #[test]
    fn pdf_glyph_scale_x_emits_scale_matrix_and_keeps_unit_scale_byte_identical() {
        let embed = EmbedFont::discover().expect("번들 NanumGothic 임베드 가능");
        let empty_doc = SemanticDoc::default();
        let render_uncompressed = |scale_x: f64, italic: bool| -> Vec<u8> {
            let tree = PageLayerTree {
                schema_version: hwp_model::layout::PAINT_SCHEMA_VERSION,
                width: 20_000.0,  // 200 pt
                height: 20_000.0, // 200 pt
                ops: vec![PaintOp::Glyph {
                    x: 10_000.0, // 100 pt
                    y: 10_000.0, // 100 pt
                    ch: ':',
                    size: 1_000.0, // 10 pt
                    color: Color::default(),
                    bold: false,
                    italic,
                    font: None,
                    cluster: None,
                    scale_x,
                    ink_dx: 0.0,
                }],
            };
            let mut document = Document::new_with(krilla::SerializeSettings {
                compress_content_streams: false,
                ..Default::default()
            });
            lower_tree_to_page(&mut document, &tree, &empty_doc, Some(&embed), 0);
            document.finish().expect("krilla finish")
        };

        // scale_x == 1.0: 루트 변환 `1 0 0 -1 0 200 cm` 만 나오고 가로 스케일 행렬이 없다.
        let unscaled = render_uncompressed(1.0, false);
        let unscaled_text = String::from_utf8_lossy(&unscaled);
        assert!(
            unscaled_text.contains("1 0 0 -1 0 200 cm"),
            "unscaled glyph keeps plain root CTM"
        );
        assert!(
            !unscaled_text.contains("0.75 0 0 -1"),
            "unscaled glyph emits no horizontal scale matrix"
        );
        // 결정성/바이트 동일 확인: 같은 scale_x=1.0 트리 재실행 시 바이트 완전 일치.
        assert_eq!(unscaled, render_uncompressed(1.0, false));

        // scale_x == 0.75 at x=100pt, page_h=200pt → tx = 100 * (1 - 0.75) = 25pt → `0.75 0 0 -1 25 200 cm`.
        let scaled = render_uncompressed(0.75, false);
        let scaled_text = String::from_utf8_lossy(&scaled);
        assert!(
            scaled_text.contains("0.75 0 0 -1 25 200 cm"),
            "scaled glyph must emit horizontal scale CTM anchored at bx=100pt"
        );
        assert_ne!(unscaled, scaled);

        // italic + scale_x 합성 시 스택 불균형 없이 유효한 PDF 생성 + sx=0.75 적용.
        let scaled_italic = render_uncompressed(0.75, true);
        let scaled_italic_text = String::from_utf8_lossy(&scaled_italic);
        assert!(scaled_italic.starts_with(b"%PDF-"));
        assert!(
            scaled_italic_text.contains("0.75 0 "),
            "scaled italic glyph keeps sx=0.75 in composed CTM"
        );
    }

    /// ☐ ☑ ☒ are drawn as lines when the face has no glyph for them (no bundled face has): one box, and the
    /// mark in it. A character the face has stays text.
    #[test]
    fn a_ballot_box_no_face_has_is_drawn_as_lines() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .expect("bundled face");
        assert!(!enclosed_coverage(&bytes, 0).contains(&'☐'));
        let embed = EmbedFont {
            font: Font::new(bytes.into(), 0).expect("face"),
            ..EmbedFont::discover().expect("bundled faces")
        };
        let embed = EmbedFont {
            enclosed_cover: EnclosedCoverage::default(),
            ..embed
        };
        let content = |ch: char| -> String {
            let tree = PageLayerTree {
                schema_version: hwp_model::layout::PAINT_SCHEMA_VERSION,
                width: 20_000.0,
                height: 20_000.0,
                ops: vec![PaintOp::Glyph {
                    x: 10_000.0,
                    y: 10_000.0,
                    ch,
                    size: 1_000.0,
                    color: Color::default(),
                    bold: false,
                    italic: false,
                    font: None,
                    cluster: None,
                    scale_x: 1.0,
                    ink_dx: 0.0,
                }],
            };
            let mut document = Document::new_with(krilla::SerializeSettings {
                compress_content_streams: false,
                ..Default::default()
            });
            lower_tree_to_page(
                &mut document,
                &tree,
                &SemanticDoc::default(),
                Some(&embed),
                0,
            );
            String::from_utf8_lossy(&document.finish().expect("finish")).into_owned()
        };
        // Line widths in pt: the box 0.04 em, the tick 0.07 em, each stroke of the cross 0.06 em.
        let widths = |pdf: &str| {
            let words: Vec<&str> = pdf.split_whitespace().collect();
            ["0.4", "0.7", "0.6"].map(|w| words.windows(2).filter(|p| *p == [w, "w"]).count())
        };
        assert_eq!(widths(&content('☐')), [1, 0, 0]);
        assert_eq!(widths(&content('☑')), [1, 1, 0]);
        assert!(widths(&content('☒'))[2] >= 1);
        assert!(
            !content('☐').contains(" Tf"),
            "no text is drawn for the box"
        );
        assert!(content('가').contains(" Tf"));
    }

    /// #638 — `PaintOp::Glyph.ink_dx` moves the glyph's drawn origin and nothing else: a glyph at x = 100pt
    /// with `ink_dx` = −5pt writes the same bytes as one at x = 95pt with no offset, also under a `scale_x`
    /// (which anchors at the drawn origin, as in the SVG backend), and `ink_dx == 0` changes nothing.
    #[test]
    fn pdf_glyph_ink_dx_draws_at_x_plus_ink_dx() {
        let embed = EmbedFont::discover().expect("번들 NanumGothic 임베드 가능");
        let empty_doc = SemanticDoc::default();
        let render_uncompressed = |x: f64, scale_x: f64, ink_dx: f64| -> Vec<u8> {
            let tree = PageLayerTree {
                schema_version: hwp_model::layout::PAINT_SCHEMA_VERSION,
                width: 20_000.0,
                height: 20_000.0,
                ops: vec![PaintOp::Glyph {
                    x,
                    y: 10_000.0,
                    ch: '【',
                    size: 1_000.0,
                    color: Color::default(),
                    bold: false,
                    italic: false,
                    font: None,
                    cluster: None,
                    scale_x,
                    ink_dx,
                }],
            };
            let mut document = Document::new_with(krilla::SerializeSettings {
                compress_content_streams: false,
                ..Default::default()
            });
            lower_tree_to_page(&mut document, &tree, &empty_doc, Some(&embed), 0);
            document.finish().expect("krilla finish")
        };
        let at_100 = render_uncompressed(10_000.0, 1.0, 0.0);
        let pulled = render_uncompressed(10_000.0, 1.0, -500.0);
        assert_ne!(at_100, pulled, "ink_dx 가 그리는 자리를 옮긴다");
        assert_eq!(
            pulled,
            render_uncompressed(9_500.0, 1.0, 0.0),
            "x + ink_dx 에 그린다"
        );
        assert_eq!(
            render_uncompressed(10_000.0, 0.75, -500.0),
            render_uncompressed(9_500.0, 0.75, 0.0),
            "가로 비율도 옮긴 원점에서"
        );
    }
}
