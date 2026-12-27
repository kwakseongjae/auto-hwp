//! Declarative typography style — the *separable* half of the typography subsystem.
//!
//! `CharShape`/`ParaShape` are pure inputs (HWP5 ↔ HWPX map 1:1) referenced by index
//! from runs/paragraphs (mirroring OWPML's `header.xml` dedup pools via
//! `charPrIDRef`/`paraPrIDRef`). The *layout* half (line breaking, justification,
//! kinsoku, pagination) lives in `hwp-typeset` behind the `LayoutEngine` trait.
//!
//! Field/enum names follow the HWP 5.0 / OWPML model. Bit layouts and exact value
//! ranges must be cross-checked against the official spec before freezing the binary
//! decoder (see PLAN §3.1 open risks).

use crate::types::{Color, HwpUnit};

/// The 7 per-script slots HWP carries for character formatting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptClass {
    Hangul = 0,
    Latin = 1,
    Hanja = 2,
    Japanese = 3,
    Other = 4,
    Symbol = 5,
    User = 6,
}

/// A value per script class (font face, 자간, 장평, …). HWP stores these as `[T; 7]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerScript<T>(pub [T; 7]);

impl<T: Copy + Default> Default for PerScript<T> {
    fn default() -> Self {
        PerScript([T::default(); 7])
    }
}

impl<T> PerScript<T> {
    pub fn get(&self, s: ScriptClass) -> &T {
        &self.0[s as usize]
    }
    pub fn get_mut(&mut self, s: ScriptClass) -> &mut T {
        &mut self.0[s as usize]
    }
}

impl<T: Copy> PerScript<T> {
    pub fn uniform(v: T) -> Self {
        PerScript([v; 7])
    }
}

/// 글자 모양 (character shape). All "requested" attributes are present and enumerable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharShape {
    /// Base size in HWPUNIT (pt*100).
    pub height: HwpUnit,
    /// Per-script font face id (into the font pool).
    pub face_id: PerScript<u16>,
    /// 장평 — character width scaling, 50–200 (%). NOTE: anisotropic advance/outline
    /// scale, NOT a synthetic point-size change (see PLAN §3.1).
    pub ratio: PerScript<u8>,
    /// 자간 — character spacing, -50–50 (%).
    pub spacing: PerScript<i8>,
    /// Relative size, 10–250 (%).
    pub rel_size: PerScript<u8>,
    /// Vertical offset, -100–100 (%).
    pub offset: PerScript<i8>,

    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub outline: bool,
    pub shadow: bool,
    pub emboss: bool,
    pub engrave: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub use_kerning: bool,
    pub use_font_space: bool,

    pub text_color: Color,
    pub shade_color: Color,
    pub underline_color: Color,

    /// Requested font family name (e.g. "맑은 고딕"), applied to all scripts. None = inherit.
    /// Resolved to per-script `face_id`s by the serializer's font interner on export.
    pub font_family: Option<String>,

    /// Per-script font NAMES (HWP's 7 [`ScriptClass`] slots: Hangul, Latin, …), `None` = inherit the
    /// document default for that script. Empty Vec = no per-script fonts requested (the common case).
    /// Takes precedence over `font_family` on export — the serializer interns each script's font into
    /// its own `<hh:fontface lang>` pool so Hangul/Latin/Hanja keep distinct faces (not one family
    /// forced onto all scripts). Lifted from a binary `.hwp`'s per-script char-shape font ids.
    pub fonts: Vec<Option<String>>,

    /// Per-script PANOSE (`typeInfo`) hints, parallel to [`Self::fonts`] (issue 058 follow-up). Populated
    /// ONLY for faces whose PANOSE definitively classifies serif/sans (see
    /// [`crate::font_class::classify_panose`]); an indeterminate/absent PANOSE stores `None` so the
    /// renderer's font-substitution falls back to the NAME heuristic. **Empty Vec = no definitive PANOSE
    /// on any slot (the common case)** — this keeps the IR (and its JSX manifest) byte-identical to
    /// pre-typeInfo. DISPLAY only: metrics/pagination never read it (058's gate invariant holds).
    pub font_panose: Vec<Option<[u8; 10]>>,
}

impl CharShape {
    /// True when no formatting overrides are set (maps to the document's default charPr —
    /// the serializer references the existing default rather than synthesizing a new entry).
    pub fn is_default(&self) -> bool {
        *self == CharShape::default()
    }

    /// The run's VISIBLE text background (글자 음영 — HWPX charPr `shadeColor`), or `None` when it
    /// paints nothing: unset (`Color::default()`, i.e. `shadeColor="none"`) or plain white. White is
    /// treated as "no shade" because binary HWP stores its 음영 없음 as white (`0xFFFFFFFF`), and the
    /// page itself is white — painting it would only cover a table cell's own fill under the text.
    /// The single source for both the readback (`highlight` of a styled run) and the renderer.
    pub fn highlight(&self) -> Option<Color> {
        let c = self.shade_color;
        let unset = c == Color::default();
        let white = c.r == 0xFF && c.g == 0xFF && c.b == 0xFF;
        (!unset && !white).then_some(c)
    }
}

/// 정렬 — three full-width modes (배분/나눔) are NOT reducible to CSS text-align.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HorizontalAlign {
    /// 양쪽
    #[default]
    Justify,
    Left,
    Right,
    Center,
    /// 배분 — distribute incl. last line, even per-char spacing.
    Distribute,
    /// 나눔 — distribute spaces only.
    DistributeSpace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Top,
    Center,
    Bottom,
}

/// 줄 간격 mode (W3C klreq 4-model).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineSpacingType {
    /// %
    #[default]
    Percent,
    /// 고정값
    Fixed,
    /// 줄 사이 간격만
    BetweenLines,
    /// 최소
    AtLeast,
}

/// 줄나눔 기준 (Latin run).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineBreakLatin {
    /// 단어
    #[default]
    KeepWord,
    /// 하이픈
    Hyphenation,
    /// 글자
    BreakWord,
}

/// 줄나눔 기준 (non-Latin / Hangul run). Hangul never hyphenates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineBreakNonLatin {
    /// 어절
    #[default]
    KeepWord,
    /// 글자
    BreakWord,
}

/// 문단 모양 (paragraph shape).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParaShape {
    pub align: HorizontalAlign,
    pub vertical_align: VerticalAlign,

    pub line_spacing_type: LineSpacingType,
    /// Interpreted per `line_spacing_type` (e.g. 160 for 160%). 0 means "not set" (the 160% default)
    /// unless [`ParaShape::zero_line_spacing`] says the source wrote 0% on purpose.
    pub line_spacing_value: i32,
    /// The source set percent line spacing to exactly 0%: each line advances 0, so the next line lands
    /// on the same position — what Hangul stores (#557). Without this flag a 0 value is "not set".
    pub zero_line_spacing: bool,

    pub left_margin: HwpUnit,
    pub right_margin: HwpUnit,
    /// 들여/내어쓰기 (negative = hanging).
    pub indent: HwpUnit,
    pub space_before: HwpUnit,
    pub space_after: HwpUnit,

    pub break_latin: LineBreakLatin,
    pub break_non_latin: LineBreakNonLatin,

    pub widow_orphan: bool,
    pub keep_with_next: bool,
    pub keep_lines: bool,
    pub page_break_before: bool,

    /// 0 = none. Index into a numbering pool (filled by the parser).
    pub numbering_id: u16,
    pub border_fill_id: u16,

    /// 글머리표 — the mark drawn before the first line (`<hh:heading type="BULLET">`).
    pub bullet: Option<Box<ParaBullet>>,
}

/// A paragraph's 글머리표: the shared definition, and what belongs to this paragraph shape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParaBullet {
    pub def: Bullet,
    pub level: u8,
    /// `<hh:paraPr checked="1">` — a 확인란 글머리표 shows [`Bullet::checked_mark`].
    pub checked: bool,
}

impl ParaBullet {
    /// The text Hangul draws, or `None` when there is nothing to draw as text (a picture bullet).
    pub fn mark(&self) -> Option<&str> {
        let checked = self.checked && !self.def.checked_mark.is_empty();
        let mark = if checked {
            &self.def.checked_mark
        } else {
            &self.def.mark
        };
        (!self.def.picture && !mark.is_empty()).then_some(mark.as_str())
    }

    /// A tick box the reader can turn on and off.
    pub fn is_tick_box(&self) -> bool {
        self.def.checkable && !self.def.picture && !self.def.checked_mark.is_empty()
    }
}

/// 글머리표 정의 (`<hh:bullet>` · HWP5 `HWPTAG_BULLET`). The mark is not text of the document: the
/// paragraph behind a tick box in a form cell is empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bullet {
    pub mark: String,
    /// The mark of a checked paragraph; empty when the bullet has none.
    pub checked_mark: String,
    /// 확인란 글머리표.
    pub checkable: bool,
    /// A picture bullet (`useImage`). Its picture is not carried.
    pub picture: bool,
    pub align: HorizontalAlign,
    pub use_inst_width: bool,
    /// Lines after the first start where the first line's text does.
    pub auto_indent: bool,
    pub width_adjust: i32,
    /// Gap between the mark and the text: percent of the font size, or HWPUNIT.
    pub text_offset: i32,
    pub text_offset_percent: bool,
    /// Char shape id of the mark; `None` = the paragraph's own.
    pub char_pr: Option<u32>,
}

impl Default for Bullet {
    fn default() -> Self {
        Bullet {
            mark: String::new(),
            checked_mark: String::new(),
            checkable: false,
            picture: false,
            align: HorizontalAlign::Left,
            use_inst_width: false,
            auto_indent: true,
            width_adjust: 0,
            text_offset: 50,
            text_offset_percent: true,
            char_pr: None,
        }
    }
}

impl ParaShape {
    /// True when no overrides are set (maps to the document's default paraPr).
    pub fn is_default(&self) -> bool {
        *self == ParaShape::default()
    }
}

/// #483 — a PARTIAL paragraph-shape edit (`SetParagraphShape`): only the `Some` fields change.
///
/// Lives next to the shape it patches so the op (the value layout reads) and the HWPX writer (the
/// attributes it patches on a clone of the paragraph's ORIGINAL `<hh:paraPr>`) apply the same change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParaShapePatch {
    /// 다음 문단과 함께 (`hh:breakSetting keepWithNext`).
    pub keep_with_next: Option<bool>,
    /// 외톨이줄 보호 (`hh:breakSetting widowOrphan`).
    pub widow_orphan: Option<bool>,
    /// 문단 앞에서 항상 쪽 나눔 (`hh:breakSetting pageBreakBefore`) — the SHARED paraPr flag, not the
    /// per-instance `<hp:p pageBreak>` hard break ([`crate::document::Paragraph::page_break_before`]).
    pub page_break_before: Option<bool>,
    pub align: Option<HorizontalAlign>,
    /// Line spacing in percent (sets `LineSpacingType::Percent`).
    pub line_spacing_pct: Option<u32>,
    /// 확인란 글머리표를 켜고 끔 (`hh:paraPr checked`). Only for a [`ParaBullet::is_tick_box`] paragraph.
    pub checked: Option<bool>,
}

impl ParaShapePatch {
    /// True when the patch changes nothing.
    pub fn is_empty(&self) -> bool {
        *self == ParaShapePatch::default()
    }

    /// `self` with every `Some` field of `later` laid over it — a second edit of the same paragraph
    /// keeps ONE derivation from the original shape instead of a chain.
    pub fn overlay(&self, later: &ParaShapePatch) -> ParaShapePatch {
        ParaShapePatch {
            keep_with_next: later.keep_with_next.or(self.keep_with_next),
            widow_orphan: later.widow_orphan.or(self.widow_orphan),
            page_break_before: later.page_break_before.or(self.page_break_before),
            align: later.align.or(self.align),
            line_spacing_pct: later.line_spacing_pct.or(self.line_spacing_pct),
            checked: later.checked.or(self.checked),
        }
    }

    /// The shape `base` becomes under this patch.
    pub fn apply(&self, base: &ParaShape) -> ParaShape {
        let mut p = base.clone();
        if let Some(v) = self.keep_with_next {
            p.keep_with_next = v;
        }
        if let Some(v) = self.widow_orphan {
            p.widow_orphan = v;
        }
        if let Some(v) = self.page_break_before {
            p.page_break_before = v;
        }
        if let Some(a) = self.align {
            p.align = a;
        }
        if let Some(pct) = self.line_spacing_pct {
            p.line_spacing_type = LineSpacingType::Percent;
            p.line_spacing_value = pct as i32;
        }
        if let (Some(v), Some(bullet)) = (self.checked, p.bullet.as_mut()) {
            bullet.checked = v;
        }
        p
    }
}
