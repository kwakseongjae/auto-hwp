//! Our own renderer — the browser-independent fidelity surface.
//!
//! Pipeline: a laid-out [`SemanticDoc`] (paginated + positioned by [`hwp_typeset::place_doc`]) →
//! [`PaintOp`]s in a [`PageLayerTree`] (paint IR, schemaVersion 3) → a [`PaintSink`] backend. The IR
//! is the contract; this crate ships one real producer ([`render_page`]) and one real sink
//! ([`SvgSink`] → one `<svg>` per page). Both replay the SAME IR, so screen == export.
//!
//! Why our own (no rhwp here): the IR is regenerated from the model, so an EDITED document renders
//! faithfully (the rhwp SVG path is faithful only for the unedited original — issue #196). The SVG
//! is real DOM (`<text>`/`<tspan>`/`<rect>`/`<image>`), giving hit-testing + vector export for free.
//!
//! [`NullRenderer`] (the trait scaffold) stays as a structural fallback that only knows the bare
//! [`LayoutResult`] (no glyph text); prefer [`render_page`], which walks the doc for real glyphs.

use base64::Engine as _;
use hwp_model::document::BinData;
use hwp_model::prelude::*;
use hwp_model::types::Color;
use hwp_typeset::{place_doc, PlacedPage};

// ---- Real renderer: SemanticDoc + placed layout → PageLayerTree (paint IR) ----

/// Render ONE page of `doc` to a [`PageLayerTree`] (paint IR), driving our own paginator/placer
/// ([`hwp_typeset::place_doc`]) over the injected `fonts`. The returned tree's `ops` are, in paint
/// order: cell shades + image brushes, borders, normal image boxes, then glyph runs on top.
///
/// `page` is 0-based; out-of-range yields `Err`. Under the `shaper` feature the glyph x-positions
/// come from real (rustybuzz) advances; otherwise the per-script approximation.
pub fn render_page(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    page: usize,
) -> Result<PageLayerTree> {
    let placed = place_doc(doc, fonts);
    let pg = placed.pages.get(page).ok_or_else(|| {
        Error::Other(format!(
            "page {page} out of range ({} pages)",
            placed.pages.len()
        ))
    })?;
    Ok(lower_page(pg))
}

/// Number of pages our own paginator produces for `doc` (so a caller can loop `render_page`).
pub fn page_count(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> usize {
    place_doc(doc, fonts).pages.len()
}

/// Lower one positioned page into the paint IR. Order matters for correct overdraw: cell fills/image
/// brushes first, borders next, then normal images and glyphs.
fn lower_page(pg: &PlacedPage) -> PageLayerTree {
    let mut ops: Vec<PaintOp> = Vec::with_capacity(
        pg.rects.len()
            + pg.lines.len()
            + pg.images.len()
            + pg.glyphs.len()
            + pg.underlines.len()
            + pg.text_shades.len(),
    );

    // 1) Fills (shading) first so borders/text sit above them.
    for r in pg.rects.iter().filter(|r| r.fill.is_some()) {
        ops.push(PaintOp::Rect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            fill: r.fill,
        });
    }
    // 1b) Raster image brushes fitted to table cells. These are decorative backgrounds, so borders
    // and text must remain above them.
    for im in pg.images.iter().filter(|im| im.is_background) {
        ops.push(PaintOp::Image {
            x: im.x,
            y: im.y,
            w: im.w,
            h: im.h,
            bin_ref: im.bin_ref.clone(),
            svg: im.svg.clone(),
        });
    }
    // 1c) Text backgrounds (글자 음영, A-1) — above cell fills/brushes, below borders and glyphs, through
    // the same filled-rect op the cell shading uses, so the SVG and PDF backends both draw them.
    for r in &pg.text_shades {
        ops.push(PaintOp::Rect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            fill: r.fill,
        });
    }
    // 2) Stroked boxes (LEGACY uniform cell borders for cells without per-edge data).
    for r in pg.rects.iter().filter(|r| r.fill.is_none()) {
        ops.push(PaintOp::Rect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            fill: None,
        });
    }
    // 2b) Per-edge styled cell borders + cell diagonals (faithful per-side color/style/width).
    for l in &pg.lines {
        ops.push(PaintOp::Line {
            x1: l.x1,
            y1: l.y1,
            x2: l.x2,
            y2: l.y2,
            color: l.color,
            style: l.style,
            width: l.width,
        });
    }
    // 3) Images / object boxes.
    for im in pg.images.iter().filter(|im| !im.is_background) {
        ops.push(PaintOp::Image {
            x: im.x,
            y: im.y,
            w: im.w,
            h: im.h,
            bin_ref: im.bin_ref.clone(),
            svg: im.svg.clone(),
        });
    }
    // 4) Glyphs (y = baseline).
    for g in &pg.glyphs {
        ops.push(PaintOp::Glyph {
            x: g.x,
            y: g.baseline,
            ch: g.ch,
            size: g.size,
            color: g.color,
            bold: g.bold,
            italic: g.italic,
            font: g.font.clone(),
            cluster: g.cluster.clone(),
            scale_x: g.scale_x,
            ink_dx: g.ink_dx,
        });
    }
    // 5) Text underline rules (#405) — after the glyphs, through the same styled-line op the cell borders
    // use, so the SVG and PDF backends both draw them with no schema change.
    for l in &pg.underlines {
        ops.push(PaintOp::Line {
            x1: l.x1,
            y1: l.y1,
            x2: l.x2,
            y2: l.y2,
            color: l.color,
            style: l.style,
            width: l.width,
        });
    }

    PageLayerTree {
        schema_version: PAINT_SCHEMA_VERSION,
        width: pg.width,
        height: pg.height,
        ops,
    }
}

/// Replay every page of `doc` through a [`PaintSink`], page by page. Convenience over the IR for a
/// backend that wants the whole document (e.g. accumulating an SVG per page). Returns one tree per
/// page so a caller can also keep the IR.
pub fn render_doc<S: PaintSink>(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    sink: &mut S,
) -> Vec<PageLayerTree> {
    let placed = place_doc(doc, fonts);
    placed
        .pages
        .iter()
        .map(|pg| {
            let tree = lower_page(pg);
            for op in &tree.ops {
                sink.paint(op);
            }
            tree
        })
        .collect()
}

// ---- Trait scaffold (structural fallback over the bare LayoutResult) ----

/// The trait-level renderer. It only sees the bare [`LayoutResult`] (line boxes, NO glyph text), so
/// it emits a structural skeleton: one stroked `Rect` per line box. For real glyph paint use the
/// free function [`render_page`] (it walks the [`SemanticDoc`] for the actual characters).
#[derive(Default)]
pub struct NullRenderer;

impl Renderer for NullRenderer {
    fn page_layer_tree(&self, layout: &LayoutResult, page: usize) -> Result<PageLayerTree> {
        let p = layout
            .pages
            .get(page)
            .ok_or(Error::Other("page out of range".into()))?;
        let ops = p
            .lines
            .iter()
            .map(|ls| PaintOp::Rect {
                x: ls.horz_pos,
                y: ls.vert_pos,
                w: ls.horz_size.max(1.0),
                h: ls.vert_size,
                fill: None,
            })
            .collect();
        Ok(PageLayerTree {
            schema_version: PAINT_SCHEMA_VERSION,
            width: p.width,
            height: p.height,
            ops,
        })
    }
}

/// A trivial sink that counts paint ops — useful for tests/diagnostics.
#[derive(Default)]
pub struct CountingSink {
    pub count: usize,
}

impl PaintSink for CountingSink {
    fn paint(&mut self, _op: &PaintOp) {
        self.count += 1;
    }
}

// ---- SVG sink: PageLayerTree → one <svg> per page ----

/// HWPUNIT per CSS px at 96 DPI (1 inch = 7200 HWPUNIT = 96 px → 75 HWPUNIT/px). The SVG `viewBox`
/// is in px so the page renders at a sane on-screen size; coordinates divide by this.
const HWPUNIT_PER_PX: f64 = 7200.0 / 96.0;

/// The thinnest cell-border stroke we draw (CSS px). Gov-doc tables are crisp hairlines; this is the
/// single floor shared by BOTH the legacy uniform box stroke AND the per-edge/diagonal lines, so the
/// two border paths read at the SAME weight (no thick/thin mismatch between cell types).
const BORDER_HAIRLINE_PX: f64 = 0.5;

/// A [`PaintSink`] that accumulates one `<svg>` document per page from the paint IR. Text becomes
/// `<text>` with per-glyph `x` (no kerning guesswork — we position each glyph ourselves), borders
/// and shading become `<rect>`, images `<image href="data:…">` when the real bytes are available
/// (resolved through [`SvgSink::with_bins`]) — else a stub `<rect>` (equation/missing/unbacked slot).
/// The result is real DOM: hit-testable + a vector export, regenerated from the IR.
///
/// Usage: `paint` every op of a page, then [`SvgSink::finish_page`] to take that page's SVG string
/// and reset for the next page. [`SvgSink::svg_for`] is a one-shot for a single [`PageLayerTree`].
/// To embed real photos, build with [`SvgSink::with_bins`] (passing `&doc.bin_data`).
#[derive(Default)]
pub struct SvgSink<'a> {
    body: String,
    width: f64,
    height: f64,
    /// Document `BinData` for resolving an `Image`'s `bin_ref` → bytes → a `data:` URI. `None`/empty
    /// keeps the light stub box (the original behaviour, used by the trait/diagnostic callers).
    bins: Option<&'a [BinData]>,
}

impl<'a> SvgSink<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a sink that resolves `Image` ops against `bins` (`&doc.bin_data`) so real photos embed as
    /// `<image href="data:…">`. Slots with no matching/decodable bytes still fall back to a stub box.
    pub fn with_bins(bins: &'a [BinData]) -> Self {
        SvgSink {
            bins: Some(bins),
            ..Default::default()
        }
    }

    /// Render a whole [`PageLayerTree`] to a standalone `<svg>` string in one call (no image bytes —
    /// image ops become stub boxes). Use [`SvgSink::svg_for_with_bins`] to embed real photos.
    pub fn svg_for(tree: &PageLayerTree) -> String {
        SvgSink::new().render(tree)
    }

    /// Like [`SvgSink::svg_for`] but resolves image `bin_ref`s against `bins` (`&doc.bin_data`) so the
    /// real photo bytes embed as a `data:` URI.
    pub fn svg_for_with_bins(tree: &PageLayerTree, bins: &'a [BinData]) -> String {
        SvgSink::with_bins(bins).render(tree)
    }

    /// Paint one whole [`PageLayerTree`] and return its `<svg>` string (shared by the `svg_for*` paths).
    fn render(mut self, tree: &PageLayerTree) -> String {
        self.begin_page(tree.width, tree.height);
        for op in &tree.ops {
            self.paint(op);
        }
        self.finish_page()
    }

    /// Start a fresh page of the given size (HWPUNIT). Resets any accumulated body.
    pub fn begin_page(&mut self, width: f64, height: f64) {
        self.body.clear();
        self.width = width;
        self.height = height;
    }

    /// Close the current page and return its `<svg>` document, resetting for the next page.
    pub fn finish_page(&mut self) -> String {
        let w_px = self.width / HWPUNIT_PER_PX;
        let h_px = self.height / HWPUNIT_PER_PX;
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.2}\" height=\"{h:.2}\" \
             viewBox=\"0 0 {w:.2} {h:.2}\">\
             <rect x=\"0\" y=\"0\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"#FFFFFF\"/>\
             {body}</svg>",
            w = w_px,
            h = h_px,
            body = self.body,
        );
        self.body.clear();
        svg
    }
}

/// HWPUNIT → px for SVG coordinates.
fn px(v: f64) -> f64 {
    v / HWPUNIT_PER_PX
}

/// XML-escape text/attribute content (`&`, `<`, `>`, `"`).
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

impl PaintSink for SvgSink<'_> {
    fn paint(&mut self, op: &PaintOp) {
        match op {
            PaintOp::Glyph { x, y, ch, size, color, bold, italic, font, cluster, scale_x, ink_dx } => {
                // One <text> per glyph: we own the x, so no font-kerning surprise. Skip whitespace.
                if ch.is_whitespace() {
                    return;
                }
                let fill = color_hex(*color);
                let mut buf = [0u8; 4];
                // Issue 062-2: an 옛한글 glyph draws its 첫가끝 자모 cluster (Some) as ONE <text> run so
                // the webview shapes the conjoining jamo; an ordinary glyph draws its single `ch`.
                let s = match cluster {
                    Some(c) => esc(c),
                    None => esc(ch.encode_utf8(&mut buf)),
                };
                // font-family: a requested family (CharShape.font_family, e.g. a 글꼴 change) is tried
                // FIRST, then the bundled free face (NanumGothic, @font-face'd in styles.css) so the
                // webview draws the SAME glyph shapes our metrics assume, then sans-serif. NOTE: a
                // requested family changes the DISPLAY only — advances still use NanumGothic metrics, so
                // a font swap re-renders without reflowing (close for same-size Korean faces).
                // font-weight:700 (bold) selects NanumGothic-Bold; font-style:italic synthesizes oblique.
                // 옛한글 cluster: prepend OFL old-hangul-capable faces (Noto Serif CJK KR / Source Han
                // Serif K) — Nanum faces DON'T compose conjoining jamo, so without an old-hangul face on
                // the host these render as separate jamo forms (see issue 062-2 재현/한계 note).
                let fam = match (cluster, font) {
                    (Some(_), Some(f)) if !f.trim().is_empty() => format!(
                        "{}, \"Noto Serif CJK KR\", \"Source Han Serif K\", \"Noto Serif KR\", NanumGothic, sans-serif",
                        esc(f)
                    ),
                    (Some(_), _) => {
                        "\"Noto Serif CJK KR\", \"Source Han Serif K\", \"Noto Serif KR\", NanumGothic, sans-serif"
                            .to_string()
                    }
                    (None, Some(f)) if !f.trim().is_empty() => {
                        format!("{}, NanumGothic, sans-serif", esc(f))
                    }
                    (None, _) => "NanumGothic, sans-serif".to_string(),
                };
                let weight = if *bold { " font-weight=\"700\"" } else { "" };
                let style = if *italic { " font-style=\"italic\"" } else { "" };
                let x_px = px(*x);
                let y_px = px(*y);
                // #638: `x` stays the advance box's left edge in the `x` attribute (SVG-reading caret code
                // takes it from there); the drawing-only origin offset rides in `transform`, and a #618
                // `scale_x` anchors at the drawn origin `x + ink_dx`.
                let dx_px = if ink_dx.is_finite() { px(*ink_dx) } else { 0.0 };
                let shifted = dx_px.abs() >= 0.005;
                let scaled = scale_x.is_finite() && *scale_x > 0.0 && (*scale_x - 1.0).abs() > 1e-6;
                let transform = if scaled {
                    let ox = x_px + if shifted { dx_px } else { 0.0 };
                    let nx = if x_px.abs() < 0.005 { 0.0 } else { -x_px };
                    let ny = if y_px.abs() < 0.005 { 0.0 } else { -y_px };
                    format!(
                        " transform=\"translate({ox:.2} {y_px:.2}) scale({scale_x:.4} 1) translate({nx:.2} {ny:.2})\""
                    )
                } else if shifted {
                    format!(" transform=\"translate({dx_px:.2} 0)\"")
                } else {
                    String::new()
                };
                self.body.push_str(&format!(
                    "<text x=\"{x_px:.2}\" y=\"{y_px:.2}\" font-size=\"{sz:.2}\" \
                     font-family=\"{fam}\"{weight}{style}{transform} fill=\"{fill}\">{s}</text>",
                    sz = px(*size),
                ));
            }
            PaintOp::Rect { x, y, w, h, fill } => match fill {
                Some(c) => self.body.push_str(&format!(
                    "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"{f}\"/>",
                    x = px(*x), y = px(*y), w = px(*w), h = px(*h), f = color_hex(*c),
                )),
                None => self.body.push_str(&format!(
                    "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" \
                     fill=\"none\" stroke=\"#000000\" stroke-width=\"{sw}\"/>",
                    x = px(*x), y = px(*y), w = px(*w), h = px(*h), sw = BORDER_HAIRLINE_PX,
                )),
            },
            PaintOp::Line { x1, y1, x2, y2, color, style, width } => {
                // One <line> per cell edge / diagonal. stroke-dasharray encodes dashed/dotted (the
                // pattern scales with the stroke width so it reads at our px sizes). Double is drawn as
                // a single solid line for now (a faithful-enough stand-in; true double-stroke later).
                // `width` is ALREADY device px (the SVG viewBox is in px) — do NOT run it through px(),
                // which would divide by HWPUNIT_PER_PX and collapse every stroke to the floor. Clamp to
                // BORDER_HAIRLINE_PX so a gov-doc hairline stays crisp and matches the legacy box stroke.
                let w = (*width).max(BORDER_HAIRLINE_PX);
                let dash = match style {
                    LineStyle::Dashed => format!(" stroke-dasharray=\"{:.2},{:.2}\"", w * 4.0, w * 3.0),
                    LineStyle::Dotted => format!(" stroke-dasharray=\"{:.2},{:.2}\"", w, w * 2.0),
                    _ => String::new(),
                };
                self.body.push_str(&format!(
                    "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" \
                     stroke=\"{c}\" stroke-width=\"{w:.2}\"{dash}/>",
                    x1 = px(*x1), y1 = px(*y1), x2 = px(*x2), y2 = px(*y2),
                    c = color_hex(*color),
                ));
            }
            PaintOp::Image { x, y, w, h, bin_ref, svg } => {
                // Equation (issue 062-5): a precomputed `<g>`-embeddable fragment rides in `svg`, in the
                // SAME page px scale as this box (rhwp renders at font-size px = HWPUNIT/75, our px()).
                // Nest it at the box origin — no scale needed, the scales coincide. `overflow:visible`
                // via no clip; the reserved box (stored width/height) is authoritative for LAYOUT, so
                // this is gate-neutral (the box was already reserved; we only fill it instead of a stub).
                if let Some(frag) = svg {
                    self.body.push_str(&format!(
                        "<g transform=\"translate({x:.2},{y:.2})\" class=\"hwp-eq\">{frag}</g>",
                        x = px(*x), y = px(*y),
                    ));
                    return;
                }
                // Resolve the bin_ref → real bytes (when a sink was built `with_bins`) → a data: URI so
                // the actual photo renders. preserveAspectRatio="none" matches the placed box exactly,
                // like an HWP image frame. Fall back to the light stub when the bytes are absent or the
                // kind isn't a known raster (equation/OLE/missing) — the slot stays visible + tagged.
                let href = self
                    .bins
                    .and_then(|bins| image_data_uri(bins, bin_ref));
                match href {
                    // `href` first (right after `<image`) so the standard `<image href="data:` grep
                    // matches; preserveAspectRatio="none" fits the box like an HWP image frame.
                    Some(uri) => self.body.push_str(&format!(
                        "<image href=\"{uri}\" x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" \
                         preserveAspectRatio=\"none\" data-bin-ref=\"{r}\"/>",
                        x = px(*x), y = px(*y), w = px(*w), h = px(*h), r = esc(bin_ref),
                    )),
                    None => self.body.push_str(&format!(
                        "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" \
                         fill=\"#F0F0F0\" stroke=\"#999999\" stroke-width=\"0.5\" data-bin-ref=\"{r}\"/>",
                        x = px(*x), y = px(*y), w = px(*w), h = px(*h), r = esc(bin_ref),
                    )),
                }
            }
        }
    }
}

/// `Color` → `#RRGGBB` for SVG (opaque; alpha not yet surfaced in the paint IR).
fn color_hex(c: Color) -> String {
    c.to_hex()
}

/// Resolve an image `bin_ref` against `bins` (`&doc.bin_data`) to a `data:<mime>;base64,<…>` URI for
/// an SVG `<image href>`. `None` when the ref is empty/missing or the bytes aren't a known raster
/// (equation/OLE/unknown) — the sink then draws a stub box. Mirrors the krilla PDF path's kind +
/// magic-byte detection so the SVG and PDF agree on which slots embed.
fn image_data_uri(bins: &[BinData], bin_ref: &str) -> Option<String> {
    if bin_ref.is_empty() {
        return None;
    }
    let bin = bins.iter().find(|b| b.bin_ref == bin_ref)?;
    if bin.bytes.is_empty() {
        return None;
    }
    let mime = image_mime(&bin.kind, &bin.bytes)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bin.bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

/// Pick the `image/*` MIME for embedding: trust a known declared `kind` first, else sniff the magic
/// bytes (a mislabeled raster still embeds). `None` for non-raster (OLE/equation/unknown) kinds.
fn image_mime(kind: &str, bytes: &[u8]) -> Option<&'static str> {
    match kind.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "webp" => Some("image/webp"),
        // Unknown/unhelpful kind: sniff the leading bytes.
        _ => sniff_mime(bytes),
    }
}

/// Best-effort magic-byte sniff → `image/*` MIME for a raster whose declared kind was unhelpful.
fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Render every page of `doc` to a vector of standalone `<svg>` strings via our own pipeline. Real
/// image bytes embed as `<image href="data:…">` (resolved through `doc.bin_data`); equation/missing
/// objects keep the light stub box.
pub fn render_doc_svg(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Vec<String> {
    place_doc(doc, fonts)
        .pages
        .iter()
        .map(|pg| SvgSink::svg_for_with_bins(&lower_page(pg), &doc.bin_data))
        .collect()
}

/// Lower `doc` to one [`PageLayerTree`] (paint IR) per page via our own paginator/placer — WITHOUT a
/// sink. This is the backend-agnostic entry: an SVG, PDF (krilla), or canvas consumer replays the
/// SAME trees, so every export matches own-render. (The SVG sink uses this under the hood via
/// [`render_doc_svg`]; PDF export in `hwp-export` consumes these directly.)
pub fn render_doc_trees(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Vec<PageLayerTree> {
    render_doc_trees_with_placement(doc, fonts).1
}

/// Lower `doc` to paint trees while retaining the exact positioned document that produced them.
/// Visual evidence and PDF export use this entry point so diagnostic regions can never come from a
/// second layout pass or a different font provider.
pub fn render_doc_trees_with_placement(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> (hwp_typeset::PlacedDoc, Vec<PageLayerTree>) {
    let placed = place_doc(doc, fonts);
    let trees = placed.pages.iter().map(lower_page).collect();
    (placed, trees)
}

/// Content-free paint ownership for one operation in the shared page tree. The mask carries no
/// glyph text, font name, image reference, source provenance, or coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticPaintCategory {
    Body,
    PageDecoration,
    /// An object intersects the body boundary and must not be guessed into either side.
    BoundaryCrossing,
}

/// An opaque per-page category mask aligned 1:1 with [`PageLayerTree::ops`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticPageMask {
    pub page_ordinal: usize,
    pub categories: Vec<DiagnosticPaintCategory>,
}

fn vertical_category(
    top: f64,
    bottom: f64,
    body_top: f64,
    body_bottom: f64,
) -> DiagnosticPaintCategory {
    if !top.is_finite() || !bottom.is_finite() {
        return DiagnosticPaintCategory::BoundaryCrossing;
    }
    if bottom <= body_top || top >= body_bottom {
        DiagnosticPaintCategory::PageDecoration
    } else if top >= body_top && bottom <= body_bottom {
        DiagnosticPaintCategory::Body
    } else {
        DiagnosticPaintCategory::BoundaryCrossing
    }
}

fn paint_category(op: &PaintOp, body_top: f64, body_bottom: f64) -> DiagnosticPaintCategory {
    match op {
        // Glyph ownership follows its baseline, matching the placed-layout comparator. An ascent may
        // legitimately cross a margin while the line itself still belongs to the body.
        PaintOp::Glyph { y, .. } if !y.is_finite() => DiagnosticPaintCategory::BoundaryCrossing,
        PaintOp::Glyph { y, .. } if *y < body_top || *y > body_bottom => {
            DiagnosticPaintCategory::PageDecoration
        }
        PaintOp::Glyph { .. } => DiagnosticPaintCategory::Body,
        PaintOp::Rect { y, h, .. } | PaintOp::Image { y, h, .. } => {
            vertical_category(*y, *y + *h, body_top, body_bottom)
        }
        PaintOp::Line { y1, y2, .. } => {
            vertical_category(y1.min(*y2), y1.max(*y2), body_top, body_bottom)
        }
    }
}

/// Classify the exact paint trees consumed by SVG and PDF into opaque body/decoration masks. This is
/// diagnostic-only: it neither rewrites the trees nor changes either backend's replay behavior.
pub fn render_doc_diagnostic_masks(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<DiagnosticPageMask> {
    place_doc(doc, fonts)
        .pages
        .iter()
        .enumerate()
        .map(|(page_ordinal, page)| {
            let tree = lower_page(page);
            let body_bottom = page.height - page.margin_bottom;
            DiagnosticPageMask {
                page_ordinal,
                categories: tree
                    .ops
                    .iter()
                    .map(|op| paint_category(op, page.margin_top, body_bottom))
                    .collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_typeset::ApproxFontMetrics;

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
    fn diagnostic_mask_fails_closed_for_crossing_and_nonfinite_nontext_paint() {
        let crossing = PaintOp::Line {
            x1: 0.0,
            y1: 1_000.0,
            x2: 1_000.0,
            y2: 3_000.0,
            color: Color::default(),
            style: LineStyle::Solid,
            width: 1.0,
        };
        let non_finite = PaintOp::Image {
            x: 0.0,
            y: f64::NAN,
            w: 10.0,
            h: 10.0,
            bin_ref: "not-observed-by-mask".into(),
            svg: None,
        };
        let decoration = PaintOp::Rect {
            x: 0.0,
            y: 500.0,
            w: 10.0,
            h: 10.0,
            fill: None,
        };
        assert_eq!(
            paint_category(&crossing, 2_000.0, 18_000.0),
            DiagnosticPaintCategory::BoundaryCrossing
        );
        assert_eq!(
            paint_category(&non_finite, 2_000.0, 18_000.0),
            DiagnosticPaintCategory::BoundaryCrossing
        );
        assert_eq!(
            paint_category(&decoration, 2_000.0, 18_000.0),
            DiagnosticPaintCategory::PageDecoration
        );
    }

    #[test]
    fn render_page_emits_glyph_ops() {
        let doc = doc_with(vec![Block::Paragraph(para("가나"))]);
        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        let glyphs = tree
            .ops
            .iter()
            .filter(|o| matches!(o, PaintOp::Glyph { .. }))
            .count();
        assert_eq!(glyphs, 2, "two glyph ops");
        assert_eq!(tree.schema_version, PAINT_SCHEMA_VERSION);
        assert!(tree.width > 0.0 && tree.height > 0.0);
    }

    #[test]
    fn ratio_scales_svg_glyphs_while_negative_spacing_only_moves_the_next_x() {
        let mut doc = doc_with(vec![Block::Paragraph(para("가나"))]);
        doc.char_shapes[0].ratio = PerScript::uniform(80);
        doc.char_shapes[0].spacing = PerScript::uniform(-10);

        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        let glyphs: Vec<(f64, f64, f64)> = tree
            .ops
            .iter()
            .filter_map(|op| match op {
                PaintOp::Glyph {
                    x, size, scale_x, ..
                } => Some((*x, *size, *scale_x)),
                _ => None,
            })
            .collect();
        assert_eq!(glyphs.len(), 2);
        assert_eq!(glyphs[0].2, 0.8, "한글 윤곽은 장평 80%");
        assert_eq!(glyphs[1].2, 0.8, "둘째 한글 윤곽도 장평 80%");
        assert!(
            (glyphs[1].0 - glyphs[0].0 - glyphs[0].1 * 0.72).abs() < 1e-9,
            "다음 x는 장평 80% × 자간 계수 90% = 0.72em"
        );

        let svg = &render_doc_svg(&doc, &ApproxFontMetrics)[0];
        assert!(svg.contains("scale(0.8000 1)"), "장평 변환: {svg}");
        for (x, _, _) in &glyphs {
            assert!(
                svg.contains(&format!("<text x=\"{:.2}\"", px(*x))),
                "배치 x를 그대로 싣는다: {svg}"
            );
        }
    }

    #[test]
    fn explicit_ratio_100_document_keeps_default_svg_bytes() {
        let default_doc = doc_with(vec![Block::Paragraph(para("가나 100%"))]);
        let mut explicit = default_doc.clone();
        explicit.char_shapes[0].ratio = PerScript::uniform(100);

        let default_svg = render_doc_svg(&default_doc, &ApproxFontMetrics);
        let explicit_svg = render_doc_svg(&explicit, &ApproxFontMetrics);
        assert_eq!(explicit_svg, default_svg, "장평 100% SVG 바이트 동일");
        assert!(
            explicit_svg
                .iter()
                .all(|page| !page.contains("scale(1.0000 1)")),
            "단위 배율은 새 transform을 만들지 않는다"
        );
    }

    #[test]
    fn column_separator_uses_the_shared_line_ir_and_svg_sink() {
        let mut paragraph = para("두 단");
        paragraph.column_layout_before = Some(ColumnLayout {
            widths: vec![2_000, 2_000],
            gaps: vec![1_000],
            separator: Some(ColumnSeparator {
                color: Color {
                    r: 255,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                style: LineStyle::Dashed,
                width_px: 0.7,
            }),
            ..ColumnLayout::default()
        });
        let mut doc = doc_with(vec![Block::Paragraph(paragraph)]);
        doc.sections[0].page = PageSetup {
            width: 5_000,
            height: 6_000,
            margin_left: 0,
            margin_right: 0,
            margin_top: 0,
            margin_bottom: 0,
            ..PageSetup::default()
        };
        let tree = render_page(&doc, &ApproxFontMetrics, 0).expect("column page renders");
        assert!(tree.ops.iter().any(|operation| {
            matches!(
                operation,
                PaintOp::Line {
                    x1,
                    x2,
                    color,
                    style: LineStyle::Dashed,
                    width,
                    ..
                } if *x1 == 2_500.0 && *x2 == 2_500.0 && color.r == 255 && *width == 0.7
            )
        }));
        let svg = &render_doc_svg(&doc, &ApproxFontMetrics)[0];
        assert!(svg.contains("<line"));
        assert!(svg.contains("stroke-dasharray"));
    }

    #[test]
    fn old_hangul_pua_svg_carries_jamo_cluster() {
        // Issue 062-2: U+E1A7 (Hanyang-PUA) renders as its 첫가끝 자모 시퀀스 ᄀᆞ (U+1100 U+119E),
        // NOT the raw PUA codepoint (needs 함초롬) and NOT the metric proxy '가'. The IR carries the
        // cluster and the SVG draws it inside a <text> under an old-hangul-capable OFL font stack.
        let doc = doc_with(vec![Block::Paragraph(para("\u{E1A7}"))]);
        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        let has_cluster = tree.ops.iter().any(|o| {
            matches!(o, PaintOp::Glyph { cluster: Some(c), ch, .. }
                if c == "\u{1100}\u{119E}" && *ch == '\u{AC00}')
        });
        assert!(
            has_cluster,
            "IR glyph op carries the jamo cluster + metric proxy ch"
        );

        let s = &render_doc_svg(&doc, &ApproxFontMetrics)[0];
        assert!(
            s.contains('\u{1100}') && s.contains('\u{119E}'),
            "SVG has the jamo"
        );
        assert!(
            !s.contains('\u{E1A7}'),
            "no raw PUA codepoint (would need 함초롬)"
        );
        assert!(
            s.contains("Noto Serif CJK KR") || s.contains("Source Han Serif K"),
            "cluster uses an OFL old-hangul font stack"
        );
    }

    #[test]
    fn out_of_range_page_errors() {
        let doc = doc_with(vec![Block::Paragraph(para("x"))]);
        assert!(render_page(&doc, &ApproxFontMetrics, 99).is_err());
    }

    #[test]
    fn svg_contains_text_and_a_rect() {
        let doc = doc_with(vec![Block::Paragraph(para("문서"))]);
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        assert_eq!(svg.len(), 1, "one page");
        let s = &svg[0];
        assert!(
            s.starts_with("<svg") && s.ends_with("</svg>"),
            "well-formed svg envelope"
        );
        assert!(s.contains("<text"), "glyphs become <text>");
        assert!(
            s.contains('문') && s.contains('서'),
            "the actual text is present"
        );
        assert!(
            s.contains("<rect"),
            "line boxes / page background become <rect>"
        );
        assert!(s.contains("viewBox="), "has a viewBox for vector scaling");
    }

    #[test]
    fn svg_escapes_xml_special_chars() {
        let doc = doc_with(vec![Block::Paragraph(para("a<b&c"))]);
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        let s = &svg[0];
        assert!(
            s.contains("&lt;") && s.contains("&amp;"),
            "XML-special glyphs are escaped"
        );
        assert!(!s.contains("<b&c"), "no raw < or & leaks into the document");
    }

    #[test]
    fn text_color_flows_to_svg_fill() {
        let mut doc = doc_with(vec![Block::Paragraph(para("색"))]);
        // Make the run red.
        doc.char_shapes[0] = CharShape {
            text_color: Color::from_hex("#C00000").unwrap(),
            ..Default::default()
        };
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        assert!(
            svg[0].contains("fill=\"#C00000\""),
            "glyph fill carries the run's text color"
        );
    }

    /// `(x, y)` of every `<text>` and `(x1, y1, x2)` of every `<line>` in an SVG page.
    type TextsAndLines = (Vec<(f64, f64)>, Vec<(f64, f64, f64)>);

    fn texts_and_lines(svg: &str) -> TextsAndLines {
        let attr = |tag: &str, name: &str| -> f64 {
            let k = format!(" {name}=\"");
            let i = tag.find(&k).expect("attr") + k.len();
            tag[i..i + tag[i..].find('"').unwrap()].parse().unwrap()
        };
        let mut texts = Vec::new();
        let mut lines = Vec::new();
        for (i, _) in svg.match_indices('<') {
            let tag = &svg[i..i + svg[i..].find('>').unwrap()];
            if tag.starts_with("<text ") {
                texts.push((attr(tag, "x"), attr(tag, "y")));
            } else if tag.starts_with("<line ") {
                lines.push((attr(tag, "x1"), attr(tag, "y1"), attr(tag, "x2")));
            }
        }
        (texts, lines)
    }

    #[test]
    fn underline_run_draws_one_line_below_the_baseline() {
        // #405: an underlined run (⌘U, or an underlined source run) must SHOW its rule. The typesetter
        // carried `underline` per glyph but the paint lowering dropped it — no op drew the rule.
        let mut doc = doc_with(vec![Block::Paragraph(para("가나 다"))]);
        doc.char_shapes[0] = CharShape {
            underline: true,
            ..Default::default()
        };
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        let (texts, lines) = texts_and_lines(&svg[0]);
        assert_eq!(texts.len(), 3, "가 · 나 · 다 (the space draws no <text>)");
        assert_eq!(
            lines.len(),
            1,
            "one continuous rule — the space between words is underlined too"
        );
        let (x1, y1, x2) = lines[0];
        let baseline = texts[0].1;
        assert!(
            y1 > baseline && y1 < baseline + 5.0,
            "rule just below the baseline: {y1} vs {baseline}"
        );
        assert!(
            (x1 - texts[0].0).abs() < 0.01,
            "starts at the first glyph's left edge"
        );
        assert!(x2 > texts[2].0 + 1.0, "covers the last glyph's advance");
    }

    #[test]
    fn strikeout_draws_one_line_through_the_glyphs() {
        // #700: with an underline too — each is one continuous rule, spaces included.
        for underline in [false, true] {
            let mut doc = doc_with(vec![Block::Paragraph(para("가나 다"))]);
            doc.char_shapes[0] = CharShape {
                strikeout: true,
                underline,
                ..Default::default()
            };
            let svg = render_doc_svg(&doc, &ApproxFontMetrics);
            let (texts, lines) = texts_and_lines(&svg[0]);
            assert_eq!(lines.len(), 1 + usize::from(underline));
            let (x, baseline) = texts[0];
            let through: Vec<_> = lines.iter().filter(|l| l.1 < baseline).collect();
            assert_eq!(through.len(), 1, "{lines:?}");
            let (x1, y1, x2) = *through[0];
            assert!(
                y1 > baseline - 10.0 && y1 < baseline - 2.0,
                "{y1} vs {baseline}"
            );
            assert!((x1 - x).abs() < 0.01 && x2 > texts[2].0 + 1.0);
        }
    }

    #[test]
    fn underline_stops_where_the_underlined_run_stops() {
        let mut doc = doc_with(vec![Block::Paragraph(Paragraph {
            runs: vec![
                Run {
                    char_shape: 1,
                    content: vec![Inline::Text("가나".into())],
                    ..Default::default()
                },
                Run {
                    char_shape: 0,
                    content: vec![Inline::Text("다라".into())],
                    ..Default::default()
                },
            ],
            ..Default::default()
        })]);
        doc.char_shapes.push(CharShape {
            underline: true,
            ..Default::default()
        });
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        let (texts, lines) = texts_and_lines(&svg[0]);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].2 <= texts[2].0 + 0.01,
            "the rule ends at 다's left edge, not under it"
        );
        // A document without underline paints no rule at all (byte-identical to before).
        let plain = render_doc_svg(
            &doc_with(vec![Block::Paragraph(para("가나 다"))]),
            &ApproxFontMetrics,
        );
        assert!(!plain[0].contains("<line "), "no underline → no <line>");
    }

    /// `(x, y, w, h)` of every `<rect>` filled with `fill` in an SVG page (the page background is
    /// `#FFFFFF`, so a non-white fill isolates the shade rects).
    fn filled_rects(svg: &str, fill: &str) -> Vec<(f64, f64, f64, f64)> {
        let attr = |tag: &str, name: &str| -> f64 {
            let k = format!(" {name}=\"");
            let i = tag.find(&k).expect("attr") + k.len();
            tag[i..i + tag[i..].find('"').unwrap()].parse().unwrap()
        };
        let needle = format!("fill=\"{fill}\"");
        svg.match_indices("<rect ")
            .map(|(i, _)| &svg[i..i + svg[i..].find('>').unwrap()])
            .filter(|tag| tag.contains(&needle))
            .map(|tag| {
                (
                    attr(tag, "x"),
                    attr(tag, "y"),
                    attr(tag, "width"),
                    attr(tag, "height"),
                )
            })
            .collect()
    }

    fn shaded_doc(shade: Color) -> SemanticDoc {
        // 「가나」 shaded, then 「다라」 plain.
        let mut doc = doc_with(vec![Block::Paragraph(Paragraph {
            runs: vec![
                Run {
                    char_shape: 1,
                    content: vec![Inline::Text("가나".into())],
                    ..Default::default()
                },
                Run {
                    char_shape: 0,
                    content: vec![Inline::Text("다라".into())],
                    ..Default::default()
                },
            ],
            ..Default::default()
        })]);
        doc.char_shapes.push(CharShape {
            shade_color: shade,
            ..Default::default()
        });
        doc
    }

    #[test]
    fn shaded_run_paints_one_background_box_behind_its_glyphs() {
        // A-1: charPr `shadeColor` (글자 음영 / RunSpec.highlight) was written and read but never
        // painted — the run looked plain on screen and in the PDF.
        let doc = shaded_doc(Color::from_hex("#FFF2A8").unwrap());
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        let (texts, _) = texts_and_lines(&svg[0]);
        assert_eq!(texts.len(), 4);
        let rects = filled_rects(&svg[0], "#FFF2A8");
        assert_eq!(rects.len(), 1, "one box for the contiguous shaded stretch");
        let (x, y, w, h) = rects[0];
        assert!((x - texts[0].0).abs() < 0.01, "starts at 가's left edge");
        assert!(
            (x + w - texts[2].0).abs() < 0.01,
            "ends at 다's left edge — the plain run is not shaded"
        );
        let baseline = texts[0].1;
        assert!(y < baseline && baseline < y + h, "box spans the baseline");
        // Behind the text: the rect precedes the first glyph in paint order.
        let rect_at = svg[0].find("fill=\"#FFF2A8\"").unwrap();
        let text_at = svg[0].find("<text ").unwrap();
        assert!(rect_at < text_at, "background painted before the glyphs");
    }

    #[test]
    fn unset_or_white_shade_paints_nothing_and_layout_is_unchanged() {
        let plain = render_doc_svg(&shaded_doc(Color::default()), &ApproxFontMetrics);
        let white = render_doc_svg(
            &shaded_doc(Color::from_hex("#FFFFFF").unwrap()),
            &ApproxFontMetrics,
        );
        let yellow = render_doc_svg(
            &shaded_doc(Color::from_hex("#FFF2A8").unwrap()),
            &ApproxFontMetrics,
        );
        assert_eq!(
            plain, white,
            "white = 음영 없음 (binary HWP's default) — identical output"
        );
        // Shading is paint-only: every glyph sits exactly where it did without it.
        assert_eq!(texts_and_lines(&plain[0]).0, texts_and_lines(&yellow[0]).0);
        assert_eq!(
            plain[0].matches("<rect ").count() + 1,
            yellow[0].matches("<rect ").count()
        );
    }

    #[test]
    fn bold_and_italic_flow_to_svg_attrs() {
        // A bold+italic run must emit font-weight="700" and font-style="italic" on its <text> so the
        // webview selects NanumGothic-Bold / synthesizes an oblique (the gov-doc's example text).
        let mut doc = doc_with(vec![Block::Paragraph(para("기재"))]);
        doc.char_shapes[0] = CharShape {
            bold: true,
            italic: true,
            ..Default::default()
        };
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        assert!(
            svg[0].contains("font-weight=\"700\""),
            "bold run emits font-weight 700"
        );
        assert!(
            svg[0].contains("font-style=\"italic\""),
            "italic run emits font-style italic"
        );
        // A plain run emits neither.
        let mut plain = doc_with(vec![Block::Paragraph(para("평문"))]);
        plain.char_shapes[0] = CharShape::default();
        let psvg = render_doc_svg(&plain, &ApproxFontMetrics);
        assert!(
            !psvg[0].contains("font-weight"),
            "plain run has no font-weight"
        );
        assert!(
            !psvg[0].contains("font-style"),
            "plain run has no font-style"
        );
    }

    #[test]
    fn cell_text_color_flows_to_svg_fill() {
        // The guide text in gov tables is BLUE — confirm a cell run's text color reaches the SVG fill
        // through the recursive cell-glyph build (not just body paragraphs).
        let mut t = Table {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            blocks: vec![Block::Paragraph(para("안내"))],
            ..Default::default()
        });
        let mut doc = doc_with(vec![Block::Table(t)]);
        doc.char_shapes[0] = CharShape {
            text_color: Color::from_hex("#0000FF").unwrap(),
            ..Default::default()
        };
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        assert!(
            svg[0].contains("fill=\"#0000FF\""),
            "cell glyph fill carries the run's blue text color"
        );
    }

    #[test]
    fn image_paragraph_emits_image_box() {
        let mut p = Paragraph::default();
        p.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Image(ImageRef {
                bin_ref: "img1".into(),
                width: 10000,
                height: 8000,
                ..Default::default()
            })],
            ..Default::default()
        });
        let doc = doc_with(vec![Block::Paragraph(p)]);
        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        assert!(tree
            .ops
            .iter()
            .any(|o| matches!(o, PaintOp::Image { bin_ref, .. } if bin_ref == "img1")));
        // No bytes available → a tagged stub box (the slot is still visible + hit-testable).
        let svg = SvgSink::svg_for(&tree);
        assert!(
            svg.contains("data-bin-ref=\"img1\""),
            "image box tagged with its bin_ref"
        );
        assert!(
            svg.contains("fill=\"#F0F0F0\""),
            "falls back to the stub when no bytes are threaded"
        );
        assert!(
            !svg.contains("<image "),
            "no <image> element without real bytes"
        );
    }

    fn eq_paragraph(rendered_svg: Option<&str>) -> Paragraph {
        let mut p = Paragraph::default();
        p.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Equation(EquationRef {
                script: "1 over 2".into(),
                font: String::new(),
                base_unit: 1000,
                baseline: 0,
                color: Color::default(),
                width: 10000,
                height: 8000,
                treat_as_char: true,
                version: String::new(),
                rendered_svg: rendered_svg.map(str::to_string),
            })],
            ..Default::default()
        });
        p
    }

    /// Issue 062-5: a precomputed equation fragment is nested at the box origin (own-render surface).
    #[test]
    fn equation_with_rendered_svg_embeds_the_fragment() {
        let doc = doc_with(vec![Block::Paragraph(eq_paragraph(Some(
            "<text x=\"0\" y=\"10\">1</text>",
        )))]);
        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        // The IR carries the fragment on the Image op (equations ride PaintOp::Image).
        assert!(tree
            .ops
            .iter()
            .any(|o| matches!(o, PaintOp::Image { svg: Some(s), .. } if s.contains("<text"))));
        let svg = SvgSink::svg_for(&tree);
        assert!(
            svg.contains("<g transform=\"translate(") && svg.contains("class=\"hwp-eq\""),
            "fragment nested in a translated <g>: {svg}"
        );
        assert!(
            svg.contains("<text x=\"0\" y=\"10\">1</text>"),
            "fragment embedded"
        );
        // The stub box is NOT drawn when a fragment is present.
        assert!(
            !svg.contains("fill=\"#F0F0F0\""),
            "no stub rect when the equation is rendered"
        );
    }

    /// Issue 062-7: a chart rides the SAME `PaintOp::Image.svg` channel as an equation, so a chart
    /// paragraph with a rendered fragment embeds it (own-render surface) instead of the stub box.
    #[test]
    fn chart_with_rendered_svg_embeds_the_fragment() {
        let mut p = Paragraph::default();
        p.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Chart(ChartRef {
                width: 30000,
                height: 20000,
                treat_as_char: true,
                rendered_svg: Some("<g class=\"hwp-ooxml-chart\"><rect/></g>".into()),
            })],
            ..Default::default()
        });
        let doc = doc_with(vec![Block::Paragraph(p)]);
        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        assert!(tree
            .ops
            .iter()
            .any(|o| matches!(o, PaintOp::Image { svg: Some(s), bin_ref, .. }
                if s.contains("hwp-ooxml-chart") && bin_ref.is_empty())));
        let svg = SvgSink::svg_for(&tree);
        assert!(
            svg.contains("<g transform=\"translate(") && svg.contains("hwp-ooxml-chart"),
            "chart fragment nested in a translated <g>: {svg}"
        );
        assert!(
            !svg.contains("fill=\"#F0F0F0\""),
            "no stub box when the chart is rendered"
        );
    }

    /// rhwp-off / un-rendered: `rendered_svg = None` keeps the pre-062-5 stub box exactly.
    #[test]
    fn equation_without_rendered_svg_falls_back_to_stub() {
        let doc = doc_with(vec![Block::Paragraph(eq_paragraph(None))]);
        let tree = render_page(&doc, &ApproxFontMetrics, 0).unwrap();
        let svg = SvgSink::svg_for(&tree);
        assert!(
            svg.contains("fill=\"#F0F0F0\""),
            "un-rendered equation draws the stub box: {svg}"
        );
        assert!(
            !svg.contains("class=\"hwp-eq\""),
            "no <g> fragment when None"
        );
    }

    /// A 1x1 PNG (valid magic + minimal IHDR/IDAT/IEND) — enough to drive the data-URI embed path.
    const TINY_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I',
        b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn image_embeds_real_bytes_as_data_uri() {
        // When the doc carries the bin bytes, the SVG sink resolves bin_ref → a <image href="data:…">.
        let mut p = Paragraph::default();
        p.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Image(ImageRef {
                bin_ref: "photo".into(),
                width: 10000,
                height: 8000,
                ..Default::default()
            })],
            ..Default::default()
        });
        let mut doc = doc_with(vec![Block::Paragraph(p)]);
        doc.bin_data.push(BinData {
            bin_ref: "photo".into(),
            bytes: TINY_PNG.to_vec(),
            kind: "png".into(),
        });
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        let s = &svg[0];
        assert!(
            s.contains("<image "),
            "real bytes render as an <image> element"
        );
        assert!(
            s.contains("href=\"data:image/png;base64,"),
            "embedded as a base64 PNG data URI"
        );
        assert!(
            s.contains("data-bin-ref=\"photo\""),
            "still tagged with the bin_ref"
        );
        assert!(
            !s.contains("fill=\"#F0F0F0\""),
            "no stub box when real bytes embed"
        );
    }

    #[test]
    fn image_falls_back_to_stub_for_non_raster_bytes() {
        // An OLE/equation object (non-raster bytes) keeps the light stub box even when present.
        let mut p = Paragraph::default();
        p.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Image(ImageRef {
                bin_ref: "eq".into(),
                width: 10000,
                height: 8000,
                ..Default::default()
            })],
            ..Default::default()
        });
        let mut doc = doc_with(vec![Block::Paragraph(p)]);
        doc.bin_data.push(BinData {
            bin_ref: "eq".into(),
            bytes: vec![0x01, 0x02, 0x03, 0x04],
            kind: "ole".into(),
        });
        let svg = render_doc_svg(&doc, &ApproxFontMetrics);
        let s = &svg[0];
        assert!(!s.contains("<image "), "non-raster bytes don't embed");
        assert!(s.contains("fill=\"#F0F0F0\""), "they keep the stub box");
        assert!(s.contains("data-bin-ref=\"eq\""), "stub still tagged");
    }

    #[test]
    fn counting_sink_counts_every_op() {
        let doc = doc_with(vec![Block::Paragraph(para("가나다"))]);
        let mut c = CountingSink::default();
        let trees = render_doc(&doc, &ApproxFontMetrics, &mut c);
        let total: usize = trees.iter().map(|t| t.ops.len()).sum();
        assert_eq!(c.count, total, "the sink saw every op");
        assert!(c.count >= 3, "at least the three glyphs");
    }

    #[test]
    fn null_renderer_still_emits_line_boxes() {
        // The trait scaffold falls back to one stroked rect per line box.
        let doc = doc_with(vec![Block::Paragraph(para("가나다"))]);
        let layout = NaiveLayoutShim::layout(&doc);
        let tree = NullRenderer.page_layer_tree(&layout, 0).unwrap();
        assert!(tree
            .ops
            .iter()
            .all(|o| matches!(o, PaintOp::Rect { fill: None, .. })));
        assert!(!tree.ops.is_empty(), "one rect per line");
    }

    /// Tiny shim so the NullRenderer test doesn't depend on hwp-typeset's LayoutEngine import path.
    struct NaiveLayoutShim;
    impl NaiveLayoutShim {
        fn layout(doc: &SemanticDoc) -> LayoutResult {
            hwp_typeset::NaiveLayout
                .layout(doc, &ApproxFontMetrics)
                .unwrap()
        }
    }

    #[test]
    fn svg_sink_glyph_scale_x_emits_transform_and_keeps_unit_scale_byte_identical() {
        let make_tree = |scale_x: f64| PageLayerTree {
            schema_version: PAINT_SCHEMA_VERSION,
            width: 15_000.0,
            height: 22_500.0,
            ops: vec![PaintOp::Glyph {
                x: 7_500.0,
                y: 15_000.0,
                ch: ':',
                size: 1_000.0,
                color: Color::default(),
                bold: false,
                italic: false,
                font: None,
                cluster: None,
                scale_x,
                ink_dx: 0.0,
            }],
        };

        // scale_x == 1.0: 이전 출력과 바이트 동일(transform 속성 없음).
        let unscaled = SvgSink::svg_for(&make_tree(1.0));
        let expected_unscaled = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200.00\" height=\"300.00\" \
             viewBox=\"0 0 200.00 300.00\">\
             <rect x=\"0\" y=\"0\" width=\"200.00\" height=\"300.00\" fill=\"#FFFFFF\"/>\
             <text x=\"100.00\" y=\"200.00\" font-size=\"13.33\" font-family=\"NanumGothic, sans-serif\" fill=\"#000000\">:</text>\
             </svg>";
        assert_eq!(unscaled, expected_unscaled);

        // scale_x != 1.0: 글자 왼쪽 x 기준 가로 비율 변환을 싣고 x/y 는 그대로 둔다.
        let scaled = SvgSink::svg_for(&make_tree(0.75));
        assert!(
            scaled.contains(
                "transform=\"translate(100.00 200.00) scale(0.7500 1) translate(-100.00 -200.00)\""
            ),
            "scaled SVG must carry horizontal scale transform around (x, y): {scaled}"
        );
        assert!(
            scaled.contains("<text x=\"100.00\" y=\"200.00\""),
            "x/y attributes remain unchanged: {scaled}"
        );
    }

    /// #638 — `ink_dx` moves only the DRAWN origin: the `<text x>` attribute stays the logical advance-box
    /// left edge (SVG-reading caret/selection code takes it from there) and the offset rides in
    /// `transform`. `ink_dx == 0` emits nothing new (byte-identical, the expected string above). With a
    /// `scale_x` too, the scale anchors at the drawn origin `x + ink_dx`.
    #[test]
    fn svg_sink_glyph_ink_dx_moves_the_drawn_origin_and_keeps_the_x_attribute() {
        let make_tree = |scale_x: f64, ink_dx: f64| PageLayerTree {
            schema_version: PAINT_SCHEMA_VERSION,
            width: 15_000.0,
            height: 22_500.0,
            ops: vec![PaintOp::Glyph {
                x: 7_500.0,
                y: 15_000.0,
                ch: '【',
                size: 1_000.0,
                color: Color::default(),
                bold: false,
                italic: false,
                font: Some("Nanum Myeongjo".into()),
                cluster: None,
                scale_x,
                ink_dx,
            }],
        };
        let plain = SvgSink::svg_for(&make_tree(1.0, 0.0));
        assert!(
            !plain.contains("transform"),
            "ink_dx 0 은 변환이 없다: {plain}"
        );

        // -390 HWPUNIT = -5.20 px.
        let shifted = SvgSink::svg_for(&make_tree(1.0, -390.0));
        assert!(
            shifted.contains("<text x=\"100.00\" y=\"200.00\""),
            "x 속성은 논리 x 그대로: {shifted}"
        );
        assert!(
            shifted.contains("transform=\"translate(-5.20 0)\""),
            "그리는 원점만 옮긴다: {shifted}"
        );

        let both = SvgSink::svg_for(&make_tree(0.75, -390.0));
        assert!(
            both.contains("<text x=\"100.00\" y=\"200.00\""),
            "x 속성은 논리 x 그대로: {both}"
        );
        assert!(
            both.contains(
                "transform=\"translate(94.80 200.00) scale(0.7500 1) translate(-100.00 -200.00)\""
            ),
            "가로 비율은 옮긴 원점(94.80)에서: {both}"
        );
    }
}
