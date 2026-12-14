//! Capability traits — the swap points. Each external capability sits behind one
//! of these. rhwp and our own crates are interchangeable implementations.
//! See `docs/DEPENDENCY-STRATEGY.md` (§1 capability boundary, §2 replaceability ladder).

use crate::document::SemanticDoc;
use crate::error::Result;
use crate::layout::{LayoutResult, PageLayerTree};
use crate::types::SourceFormat;

/// bytes → SemanticDoc.
pub trait DocumentParser {
    fn can_parse(&self, fmt: SourceFormat) -> bool;
    fn parse(&self, bytes: &[u8], fmt: SourceFormat) -> Result<SemanticDoc>;
}

/// SemanticDoc + fonts → line segments / pagination.
pub trait LayoutEngine {
    fn layout(&self, doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Result<LayoutResult>;
}

/// LayoutResult → paint IR (consumed by a `PaintSink` backend).
pub trait Renderer {
    fn page_layer_tree(&self, layout: &LayoutResult, page: usize) -> Result<PageLayerTree>;
}

/// SemanticDoc → .hwpx bytes. **Always ours** (rhwp's serializer is Hancom-incompatible).
/// Implementations MUST do dirty-only re-serialization (untouched parts byte-verbatim).
pub trait HwpxSerializer {
    fn serialize(&self, doc: &SemanticDoc) -> Result<Vec<u8>>;
    /// Hancom-strict editor-open safety gate (PR#40 triad + structural checks).
    fn validate_open_safety(&self, bytes: &[u8]) -> SafetyReport;
}

/// Glyph metrics — the one hard external coupling of the layout engine.
/// Inject explicitly; pin fonts in golden tests so layout is reproducible.
#[derive(Clone, Debug)]
pub struct FontKey {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// True when `family` is not an exact host-registered face (substituted or approximate
    /// fallback). Defaults to `true`.
    pub substituted: bool,
}

impl Default for FontKey {
    fn default() -> Self {
        Self {
            family: String::new(),
            bold: false,
            italic: false,
            substituted: true,
        }
    }
}

pub trait FontMetricsProvider {
    /// Advance width in HWPUNIT. 자간/장평 are applied by the layout engine on top.
    fn advance_width(&self, font: &FontKey, ch: char, size_hwpunit: i32) -> f64;

    /// Natural line height in HWPUNIT for a line whose tallest glyph is `size_hwpunit` (EM) — the
    /// box the layout engine stacks before applying the paragraph's percent line-spacing. The
    /// DEFAULT is the flat EM (`size_hwpunit`), matching the historical approximation; a real shaper
    /// overrides this with the font's `ascent + descent + line_gap` so rows match the actual face
    /// (Korean faces run ~1.15–1.3 EM, which is why flat-EM rows paginate a touch too tight).
    fn line_height(&self, size_hwpunit: i32) -> f64 {
        size_hwpunit.max(1) as f64
    }

    /// True when the provider carries an INJECTED face registered under exactly this family name
    /// (폰트 제공 — explicit-family bypass): a run EXPLICITLY set to a registered catalog family
    /// (e.g. "Pretendard", 전부 OFL) renders/embeds with that face instead of the 058 class
    /// substitute. DISPLAY-only consumers ask this; metrics stay family-blind (V5 게이트 불변).
    /// Default `false` keeps every no-injection provider (Approx/Null/test doubles) byte-identical.
    fn has_family(&self, _family: &str) -> bool {
        false
    }

    /// The REAL advance (HWPUNIT, no 자간/장평) of the face that will DRAW `ch` (identified by
    /// `drawn_font`, i.e. `PlacedGlyph.font`, plus `font.bold`), when it differs in kind from the
    /// layout advance (a substituted face laid out with the measured table). `None` = unknown
    /// (default). Used only by the drawing step to scale a wider substituted glyph horizontally into
    /// its layout slot — layout never reads it.
    fn drawn_advance(
        &self,
        _font: &FontKey,
        _drawn_font: Option<&str>,
        _ch: char,
        _size_hwpunit: i32,
    ) -> Option<f64> {
        None
    }

    /// The horizontal INK extent `(left, right)` in HWPUNIT, measured from the glyph origin, of the
    /// face that will DRAW `ch` (same face choice as [`Self::drawn_advance`]). `None` = unknown
    /// (default). Used only by the drawing step to pull a glyph whose ink sits to the right of its
    /// origin (a 명조 전각 여는 괄호 such as `【`) back inside a layout slot narrower than the face's
    /// own advance — layout never reads it.
    fn drawn_ink_x(
        &self,
        _font: &FontKey,
        _drawn_font: Option<&str>,
        _ch: char,
        _size_hwpunit: i32,
    ) -> Option<(f64, f64)> {
        None
    }
}

/// Result of the editor-open-safety acceptance gate.
#[derive(Clone, Debug, Default)]
pub struct SafetyReport {
    pub ok: bool,
    /// Blocking issues (each individually causes Hancom to reject the file).
    pub blocking: Vec<String>,
    /// Non-blocking compatibility hints (esp. macOS Hancom).
    pub warnings: Vec<String>,
}
