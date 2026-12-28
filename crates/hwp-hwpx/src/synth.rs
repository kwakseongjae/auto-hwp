//! header.xml shape **synthesis** — the foundation for AI-controlled typography.
//!
//! Strategy: to emit a run/paragraph with formatting that isn't already in the document's pools,
//! we **clone the document's default `<hh:charPr>` / `<hh:paraPr>` element and patch the requested
//! overrides onto it**, then give it a fresh id above the existing max and append it to the pool
//! (bumping `itemCnt`). Cloning Hancom's own default element guarantees the synthesized entry has
//! a valid `fontRef`, the required children, and the strict child order the oracle demands — far
//! safer than building from scratch. (Before this, bold reused a *colored* charPr → blue bold.)

use hwp_model::prelude::*;

/// The first `<hh:charPr …>…</hh:charPr>` element in header.xml (conventionally id="0", the
/// default). The trailing space in the open delimiter avoids matching the `<hh:charProperties>`
/// container (whose name also begins with "charPr").
pub fn default_char_pr(header: &str) -> Option<&str> {
    element(header, "<hh:charPr ", "</hh:charPr>")
}

/// Parse the existing `charPr`/`paraPr`/`borderFill` pools from header.xml into typed values keyed by
/// XML id (issue #003 P1 + #196 Batch C/D — the inverse of synthesis; lets the editor read existing
/// formatting and layout/render resolve table borders/shading + char fonts).
pub fn parse_header_pools(header: &str) -> HeaderPools {
    let mut pools = HeaderPools::default();
    // D2 (#196): the Hangul `<hh:fontface>` pool (id → face name). A charPr's `<hh:fontRef hangul>`
    // resolves against this to a family name so serif 명조 vs gothic renders correctly (at minimum,
    // text no longer collapses to one family). Hangul is the primary script for Korean documents.
    let hangul_fonts = parse_fontface_lang(header, "HANGUL");
    // Per-script pools in [`ScriptClass`] order. The renderer prefers `fonts[slot]` over the single
    // `font_family` (place.rs), so resolving only HANGUL forced Latin/Hanja runs onto the Korean
    // face — the `.hwp` lift fills all seven, which is why the same document rendered differently.
    const LANGS: [&str; 7] = [
        "HANGUL", "LATIN", "HANJA", "JAPANESE", "OTHER", "SYMBOL", "USER",
    ];
    let script_fonts: Vec<_> = LANGS
        .iter()
        .map(|l| parse_fontface_lang(header, l))
        .collect();
    each_element(header, "<hh:charPr ", "</hh:charPr>", |elem| {
        if let Some(id) = first_attr(elem, "id").and_then(|v| v.parse().ok()) {
            let mut cs = parse_char_pr(elem);
            if let Some(fam) = fontref_family(elem, &hangul_fonts) {
                cs.font_family = Some(fam);
            }
            if let Some(ids) = per_script(elem, "fontRef") {
                let names: Vec<Option<String>> = (0..7)
                    .map(|i| script_fonts[i].get(&(ids[i] as u64)).cloned())
                    .collect();
                // Empty Vec = "no per-script fonts requested" (IR contract) — only store when at
                // least one slot resolved, so documents without a fontface pool stay byte-identical.
                if names.iter().any(Option::is_some) {
                    cs.fonts = names;
                }
            }
            pools.char.insert(id, cs);
        }
    });
    let bullets = parse_bullets(header);
    each_element(header, "<hh:paraPr ", "</hh:paraPr>", |elem| {
        if let Some(id) = first_attr(elem, "id").and_then(|v| v.parse().ok()) {
            let mut shape = parse_para_pr(elem);
            shape.bullet = parse_para_bullet(elem, &bullets).map(Box::new);
            pools.para.insert(id, shape);
        }
    });
    // C2 (#196): the borderFill pool — every table/cell's `borderFillIDRef` resolves here to its
    // real per-edge borders, background shade, and diagonal. The trailing space in the open delimiter
    // avoids matching the `<hh:borderFills>` container.
    each_element(header, "<hh:borderFill ", "</hh:borderFill>", |elem| {
        if let Some(id) = first_attr(elem, "id").and_then(|v| v.parse().ok()) {
            pools.border.insert(id, parse_border_fill(elem));
        }
    });
    pools
}

/// The `<hh:bullet>` pool (글머리표), keyed by id.
pub fn parse_bullets(header: &str) -> std::collections::BTreeMap<u64, Bullet> {
    let mut map = std::collections::BTreeMap::new();
    each_element(header, "<hh:bullet ", "</hh:bullet>", |elem| {
        let Some((a0, a1)) = tag_range(elem, "<hh:bullet") else {
            return;
        };
        let open = &elem[a0..a1];
        let Some(id) = tag_attr(open, "id").and_then(|v| v.parse().ok()) else {
            return;
        };
        let head = tag_range(elem, "<hh:paraHead").map_or("", |(b0, b1)| &elem[b0..b1]);
        let text = |name| {
            tag_attr(open, name)
                .and_then(|v| quick_xml::escape::unescape(v).ok())
                .unwrap_or_default()
                .into_owned()
        };
        let on = |name| matches!(tag_attr(head, name), Some("1") | Some("true"));
        let number = |name| tag_attr(head, name).and_then(|v| v.parse::<i32>().ok());
        map.insert(
            id,
            Bullet {
                mark: text("char"),
                checked_mark: text("checkedChar"),
                checkable: on("checkable"),
                picture: matches!(tag_attr(open, "useImage"), Some("1") | Some("true")),
                align: match tag_attr(head, "align") {
                    Some("CENTER") => HorizontalAlign::Center,
                    Some("RIGHT") => HorizontalAlign::Right,
                    _ => HorizontalAlign::Left,
                },
                use_inst_width: on("useInstWidth"),
                auto_indent: on("autoIndent"),
                width_adjust: number("widthAdjust").unwrap_or(0),
                text_offset: number("textOffset").unwrap_or(0),
                text_offset_percent: tag_attr(head, "textOffsetType") != Some("HWPUNIT"),
                char_pr: tag_attr(head, "charPrIDRef")
                    .and_then(|v| v.parse().ok())
                    .filter(|id| *id != u32::MAX),
            },
        );
    });
    map
}

/// The 글머리표 a `<hh:paraPr>` names (`<hh:heading type="BULLET" idRef level>`).
fn parse_para_bullet(
    elem: &str,
    bullets: &std::collections::BTreeMap<u64, Bullet>,
) -> Option<ParaBullet> {
    let (a0, a1) = tag_range(elem, "<hh:heading")?;
    let heading = &elem[a0..a1];
    if tag_attr(heading, "type") != Some("BULLET") {
        return None;
    }
    let id: u64 = tag_attr(heading, "idRef")?.parse().ok()?;
    let open = &elem[..elem.find('>')?];
    Some(ParaBullet {
        def: bullets.get(&id)?.clone(),
        level: tag_attr(heading, "level")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        checked: matches!(tag_attr(open, "checked"), Some("1") | Some("true")),
    })
}

/// A `<hh:bullet>` element for `bullet`. A mark with its own char shape falls back to the paragraph's:
/// `char_pr` is an id of the document it came from.
pub fn synthesize_bullet(id: u64, bullet: &Bullet) -> String {
    let bit = |v: bool| u8::from(v);
    let checked = if bullet.checked_mark.is_empty() {
        String::new()
    } else {
        format!(
            " checkedChar=\"{}\"",
            quick_xml::escape::escape(&bullet.checked_mark)
        )
    };
    format!(
        "<hh:bullet id=\"{id}\" char=\"{}\" useImage=\"0\"{checked}><hh:paraHead level=\"0\" align=\"{}\" useInstWidth=\"{}\" autoIndent=\"{}\" widthAdjust=\"{}\" textOffsetType=\"{}\" textOffset=\"{}\" numFormat=\"DIGIT\" charPrIDRef=\"{}\" checkable=\"{}\"/></hh:bullet>",
        quick_xml::escape::escape(&bullet.mark),
        align_token(bullet.align).unwrap_or("LEFT"),
        bit(bullet.use_inst_width),
        bit(bullet.auto_indent),
        bullet.width_adjust,
        if bullet.text_offset_percent { "PERCENT" } else { "HWPUNIT" },
        bullet.text_offset,
        u32::MAX,
        bit(bullet.checkable),
    )
}

/// `para_pr` with the 글머리표 `id` on it.
pub fn set_para_bullet(para_pr: &str, id: &str, bullet: &ParaBullet) -> String {
    let heading = format!(
        "<hh:heading type=\"BULLET\" idRef=\"{id}\" level=\"{}\"/>",
        bullet.level
    );
    let s = match tag_range(para_pr, "<hh:heading") {
        Some((a0, a1)) => splice_tag(para_pr, a0, a1, &heading),
        None => match tag_range(para_pr, "<hh:align") {
            Some((_, end)) => format!("{}{heading}{}", &para_pr[..end], &para_pr[end..]),
            None => insert_after_open(para_pr, &heading),
        },
    };
    set_checked(&s, bullet.checked)
}

/// `<hh:paraPr checked>` — whether a 확인란 글머리표 is ticked.
fn set_checked(para_pr: &str, checked: bool) -> String {
    let end = para_pr.find('>').map_or(para_pr.len(), |i| i + 1);
    let open = set_tag_attr(&para_pr[..end], "checked", if checked { "1" } else { "0" });
    format!("{open}{}", &para_pr[end..])
}

/// Add `fragments` to the bullet pool, making the pool (before `<hh:paraProperties>`, its OWPML place) in
/// a header without one.
pub fn add_bullets(header: &str, fragments: &str, added: usize) -> String {
    if added == 0 || header.contains("</hh:bullets>") {
        return patch_pool(header, "bullets", fragments, added);
    }
    let Some(at) = header.find("<hh:paraProperties") else {
        return header.to_string();
    };
    format!(
        "{}<hh:bullets itemCnt=\"{added}\">{fragments}</hh:bullets>{}",
        &header[..at],
        &header[at..]
    )
}

/// Attribute `name` of ONE start tag — the whole name only (`char` is not the end of `checkedChar`).
fn tag_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!(" {name}=\"");
    let start = tag.find(&pat)? + pat.len();
    let rest = &tag[start..];
    rest.find('"').map(|end| &rest[..end])
}

/// Parse one `<hh:fontface lang="{lang}">` pool into `id → face name`. Reads each `<hh:font>`'s open
/// tag (attrs live there regardless of a `<hh:typeInfo>` child or self-closing form).
fn parse_fontface_lang(header: &str, lang: &str) -> std::collections::BTreeMap<u64, String> {
    let mut map = std::collections::BTreeMap::new();
    let open = format!("<hh:fontface lang=\"{lang}\"");
    let Some(fs) = header.find(&open) else {
        return map;
    };
    let Some(rel) = header[fs..].find("</hh:fontface>") else {
        return map;
    };
    let seg = &header[fs..fs + rel];
    let mut idx = 0;
    while let Some(p) = seg[idx..].find("<hh:font ") {
        let start = idx + p;
        let Some(gt) = seg[start..].find('>') else {
            break;
        };
        let tag = &seg[start..start + gt];
        idx = start + gt + 1;
        if let (Some(id), Some(face)) = (
            first_attr(tag, "id").and_then(|v| v.parse().ok()),
            first_attr(tag, "face"),
        ) {
            if !face.is_empty() {
                map.insert(id, face.to_string());
            }
        }
    }
    map
}

/// Resolve a charPr's `<hh:fontRef hangul="N">` id → its face name via the Hangul fontface pool.
fn fontref_family(
    charpr: &str,
    hangul_fonts: &std::collections::BTreeMap<u64, String>,
) -> Option<String> {
    let fr = charpr.find("<hh:fontRef")?;
    let rel = charpr[fr..].find('>')?;
    let seg = &charpr[fr..fr + rel];
    let id: u64 = first_attr(seg, "hangul")?.parse().ok()?;
    hangul_fonts.get(&id).cloned()
}

/// Inverse of the borderFill synthesizer: read a `<hh:borderFill>` element into a [`BorderFillDef`]
/// (issue #196 Batch C). Mirrors the .hwp lift's `cell_borders`/`cell_shade`/`cell_diagonal` so a
/// resolved HWPX table/cell renders the SAME as its HWP twin through the shared renderer.
pub fn parse_border_fill(elem: &str) -> BorderFillDef {
    let mut def = BorderFillDef::default();
    const EDGES: [&str; 4] = ["leftBorder", "rightBorder", "topBorder", "bottomBorder"];
    for (i, name) in EDGES.iter().enumerate() {
        if let Some(edge) = parse_border_edge(elem, name) {
            if edge.style != LineStyle::None {
                def.has_border = true;
            }
            def.borders[i] = Some(edge);
        }
    }
    def.shade = parse_fill_shade(elem);
    def.diagonal = parse_diagonal(elem);
    def.image = parse_fill_image(elem);
    def
}

/// Read one `<hh:{child} type=.. width=.. color=..>` border edge → a [`CellEdge`]. Absent → `None`.
fn parse_border_edge(elem: &str, child: &str) -> Option<CellEdge> {
    let open = format!("<hh:{child}");
    let p = elem.find(&open)?;
    let rel = elem[p..].find("/>")?;
    let seg = &elem[p..p + rel];
    let ty = first_attr(seg, "type").unwrap_or("NONE");
    let color = first_attr(seg, "color")
        .and_then(Color::from_hex)
        .unwrap_or_default();
    Some(CellEdge {
        color: Color { a: 255, ..color },
        style: line_style_from_token(ty),
        width_px: border_width_from_token(first_attr(seg, "width").unwrap_or("0.1 mm")),
    })
}

/// The cell/table background from `<hc:fillBrush><hc:winBrush faceColor=..>`. `None` for an unfilled
/// (`faceColor="none"`), white, or pure-black (unset) cell — mirrors the .hwp lift's `cell_shade`.
///
/// Uses the LAST `<hc:winBrush>`: Hancom-native HWPX encodes a shaded cell as TWO fillBrush children —
/// the first `faceColor="none"`, the second the real color — and a streaming parser (rhwp) lets the last
/// winBrush overwrite the fill (last-wins). `find` (the FIRST) would grab the "none" and drop the fill,
/// rendering shaded form-label cells white. `rfind` is identical for the common single-winBrush case.
fn parse_fill_shade(elem: &str) -> Option<Color> {
    let p = elem.rfind("<hc:winBrush")?;
    let rel = elem[p..].find("/>").or_else(|| elem[p..].find('>'))?;
    let seg = &elem[p..p + rel];
    let face = first_attr(seg, "faceColor")?;
    if face.eq_ignore_ascii_case("none") {
        return None;
    }
    let c = Color::from_hex(face)?;
    // White = default background, pure black = unset → no signal (same skip as the .hwp lift).
    if (c.r, c.g, c.b) == (255, 255, 255) || (c.r, c.g, c.b) == (0, 0, 0) {
        return None;
    }
    Some(Color { a: 255, ..c })
}

/// The picture fill of a borderFill: its `binaryItemIDRef` and the whole `<hc:imgBrush>` element.
fn parse_fill_image(elem: &str) -> Option<(String, String)> {
    let brush = element(elem, "<hc:imgBrush", "</hc:imgBrush>")?;
    let bin_ref = first_attr(brush, "binaryItemIDRef").filter(|r| !r.is_empty())?;
    Some((bin_ref.to_string(), brush.to_string()))
}

/// The cell diagonal from the `<hh:slash>` / `<hh:backSlash>` directions + the `<hh:diagonal>` line
/// style. A diagonal draws only when a direction is set AND the diagonal line type is non-NONE
/// (mirrors the .hwp lift's `diagonal_kind` two-stage gate). Both directions → the X (`Cross`).
fn parse_diagonal(elem: &str) -> Option<CellDiagonal> {
    let rays = ["<hh:slash", "<hh:backSlash"].map(|open| diagonal_rays(elem, open));
    if rays == [0, 0] {
        return None;
    }
    let p = elem.find("<hh:diagonal")?;
    let rel = elem[p..].find("/>")?;
    let seg = &elem[p..p + rel];
    let ty = first_attr(seg, "type").unwrap_or("NONE");
    if ty == "NONE" {
        return None; // direction bit set but no diagonal line element → Hancom draws nothing
    }
    let color = first_attr(seg, "color")
        .and_then(Color::from_hex)
        .unwrap_or_default();
    Some(CellDiagonal {
        rays,
        kind: match (rays[0] != 0, rays[1] != 0) {
            (true, true) => DiagonalKind::Cross,
            (false, true) => DiagonalKind::BackSlash,
            _ => DiagonalKind::Slash,
        },
        color: Color { a: 255, ..color },
        width_px: border_width_from_token(first_attr(seg, "width").unwrap_or("0.1 mm")),
    })
}

/// [`CellDiagonal::rays`] of one direction, from the `type` of its `<hh:slash>` / `<hh:backSlash>` (0 when the element
/// is absent or `NONE`).
fn diagonal_rays(elem: &str, open: &str) -> u8 {
    let Some(p) = elem.find(open) else {
        return 0;
    };
    let Some(rel) = elem[p..].find('>') else {
        return 0;
    };
    match first_attr(&elem[p..p + rel], "type") {
        None | Some("NONE") => 0,
        Some("CENTER_BELOW") => 3,
        Some("CENTER_ABOVE") => 6,
        Some("ALL") => 7,
        Some(_) => 2,
    }
}

/// Inverse of [`diagonal_rays`].
fn diagonal_rays_token(rays: u8) -> &'static str {
    match rays {
        0 => "NONE",
        3 => "CENTER_BELOW",
        6 => "CENTER_ABOVE",
        7 => "ALL",
        _ => "CENTER",
    }
}

/// OWPML border `type` token → renderable [`LineStyle`] (inverse of [`border_type_token`], widened to
/// the full token set the .hwp lift's `lift_line_style` collapses: dash family → Dashed, dot/circle →
/// Dotted, double/triple family → Double, everything else → Solid).
pub(crate) fn line_style_from_token(ty: &str) -> LineStyle {
    match ty {
        "NONE" => LineStyle::None,
        "DASH" | "LONG_DASH" | "DASH_DOT" | "DASH_DOT_DOT" => LineStyle::Dashed,
        "DOT" | "CIRCLE" => LineStyle::Dotted,
        "DOUBLE_SLIM" | "DOUBLE" | "SLIM_THICK" | "THICK_SLIM" | "SLIM_THICK_SLIM" => {
            LineStyle::Double
        }
        _ => LineStyle::Solid,
    }
}

/// OWPML border `width` mm-token → device px (inverse of [`border_width_token`]; same 표 28 table +
/// 0.5px hairline floor the .hwp lift's `border_width_to_px` produces, so stroke weights match).
fn border_width_from_token(mm: &str) -> f64 {
    const HAIRLINE_MIN_PX: f64 = 0.5;
    const WIDTHS: [(&str, f64); 16] = [
        ("0.1 mm", 0.4),
        ("0.12 mm", 0.5),
        ("0.15 mm", 0.6),
        ("0.2 mm", 0.75),
        ("0.25 mm", 1.0),
        ("0.3 mm", 1.1),
        ("0.4 mm", 1.5),
        ("0.5 mm", 1.9),
        ("0.6 mm", 2.3),
        ("0.7 mm", 2.6),
        ("1.0 mm", 3.8),
        ("1.5 mm", 5.7),
        ("2.0 mm", 7.6),
        ("3.0 mm", 11.3),
        ("4.0 mm", 15.1),
        ("5.0 mm", 18.9),
    ];
    let t = mm.trim();
    for (tok, px) in WIDTHS {
        if tok == t {
            return px.max(HAIRLINE_MIN_PX);
        }
    }
    // Unknown token → parse the mm number (~3.78 px/mm at 96dpi), floored to the hairline.
    t.trim_end_matches("mm")
        .trim()
        .parse::<f64>()
        .ok()
        .map(|v| (v * 3.78).max(HAIRLINE_MIN_PX))
        .unwrap_or(HAIRLINE_MIN_PX)
}

/// Call `f` on each `open … close` element in `s` (non-nested pools).
fn each_element(s: &str, open: &str, close: &str, mut f: impl FnMut(&str)) {
    let mut idx = 0;
    while let Some(p) = s[idx..].find(open) {
        let start = idx + p;
        let Some(rel) = s[start..].find(close) else {
            break;
        };
        let end = start + rel + close.len();
        f(&s[start..end]);
        idx = end;
    }
}

/// Whether a `<hh:strikeout shape>` names a line (the OWPML line kinds). Hangul writes a placeholder for text
/// WITHOUT a strikeout — `3D`, next to `NONE` — as it stores a shape id past the line kinds in a `.hwp`; an
/// unknown value is no strikeout either (#700).
fn is_strikeout_line(shape: &str) -> bool {
    matches!(
        shape,
        "SOLID"
            | "DASH"
            | "DOT"
            | "DASH_DOT"
            | "DASH_DOT_DOT"
            | "LONG_DASH"
            | "CIRCLE"
            | "DOUBLE_SLIM"
            | "SLIM_THICK"
            | "THICK_SLIM"
            | "SLIM_THICK_SLIM"
            | "WAVE"
            | "DOUBLE_WAVE"
    )
}

/// Inverse of [`synthesize_char_pr`]: read a `<hh:charPr>` element into a `CharShape`.
pub fn parse_char_pr(elem: &str) -> CharShape {
    let mut cs = CharShape::default();
    if let Some(h) = first_attr(elem, "height").and_then(|v| v.parse().ok()) {
        cs.height = h;
    }
    if let Some(c) = first_attr(elem, "textColor").and_then(Color::from_hex) {
        cs.text_color = c;
    }
    if let Some(sc) = first_attr(elem, "shadeColor") {
        if sc != "none" {
            if let Some(c) = Color::from_hex(sc) {
                cs.shade_color = c;
            }
        }
    }
    cs.bold = elem.contains("<hh:bold/>");
    cs.italic = elem.contains("<hh:italic/>");
    if let Some(u) = elem.find("<hh:underline") {
        cs.underline = first_attr(&elem[u..], "type").is_some_and(|t| t != "NONE");
    }
    if let Some(s) = elem.find("<hh:strikeout") {
        cs.strikeout = first_attr(&elem[s..], "shape").is_some_and(is_strikeout_line);
    }
    // 장평/자간 — the READ half of the codec (the writer above has always re-emitted these).
    // Measured on benchmark1.hwpx: 213 of 214 `<hh:charPr>` carry `<hh:ratio>`; dropping it made
    // every run render at a neutral 100% width, over-wrapping dense gov-doc tables (+15% lines,
    // +1 page vs the same document opened as `.hwp`). `<hh:relSz>`/`<hh:offset>` come along for
    // free — same per-script shape, and reading them keeps value-dedup (`intern_shape`) from
    // collapsing charPrs that differ only in these fields (214 → 87 before this).
    if let Some(v) = per_script(elem, "ratio") {
        cs.ratio = PerScript(v.map(|x| x.clamp(0, 255) as u8));
    }
    if let Some(v) = per_script(elem, "spacing") {
        cs.spacing = PerScript(v.map(|x| x.clamp(-128, 127) as i8));
    }
    if let Some(v) = per_script(elem, "relSz") {
        cs.rel_size = PerScript(v.map(|x| x.clamp(0, 255) as u8));
    }
    if let Some(v) = per_script(elem, "offset") {
        cs.offset = PerScript(v.map(|x| x.clamp(-128, 127) as i8));
    }
    // 위/아래 첨자 — mutually exclusive markers the writer emits before `<hh:outline>`.
    cs.superscript = elem.contains("<hh:supscript/>");
    cs.subscript = !cs.superscript && elem.contains("<hh:subscript/>");
    cs
}

/// Read a per-script child (`<hh:ratio hangul=".." latin=".." …/>`) into the 7 [`ScriptClass`]
/// slots. Inverse of [`set_per_script_child`]; `None` if the child is absent (inherit).
fn per_script(elem: &str, child: &str) -> Option<[i32; 7]> {
    const ATTRS: [&str; 7] = [
        "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
    ];
    let open = format!("<hh:{child}");
    let p = elem.find(&open)?;
    let rel = elem[p..].find("/>")?;
    let tag = &elem[p..p + rel];
    let mut out = [0i32; 7];
    for (i, a) in ATTRS.iter().enumerate() {
        out[i] = first_attr(tag, a).and_then(|v| v.parse().ok()).unwrap_or(0);
    }
    Some(out)
}

/// Inverse of [`synthesize_para_pr`]: read a `<hh:paraPr>` element into a `ParaShape` (the
/// `hp:case` margin branch carries the un-doubled values).
pub fn parse_para_pr(elem: &str) -> ParaShape {
    let mut ps = ParaShape::default();
    if let Some(a) = elem.find("<hh:align") {
        ps.align = match first_attr(&elem[a..], "horizontal").unwrap_or("JUSTIFY") {
            "LEFT" => HorizontalAlign::Left,
            "RIGHT" => HorizontalAlign::Right,
            "CENTER" => HorizontalAlign::Center,
            "DISTRIBUTE" => HorizontalAlign::Distribute,
            "DISTRIBUTE_SPACE" => HorizontalAlign::DistributeSpace,
            _ => HorizontalAlign::Justify,
        };
    }
    if let Some(ls) = elem.find("<hh:lineSpacing") {
        if let Some(v) = first_attr(&elem[ls..], "value").and_then(|v| v.parse::<i32>().ok()) {
            // `type` was hardcoded to Percent — a document authored with FIXED/AT_LEAST spacing
            // (e.g. `value="1600" unit="HWPUNIT"`) was read as *1600 percent* line spacing. The
            // repo corpus is all-PERCENT so it never fired, but any fixed-spacing form would.
            ps.line_spacing_type = match first_attr(&elem[ls..], "type").unwrap_or("PERCENT") {
                "FIXED" => LineSpacingType::Fixed,
                "BETWEEN_LINES" => LineSpacingType::BetweenLines,
                "AT_LEAST" => LineSpacingType::AtLeast,
                _ => LineSpacingType::Percent,
            };
            // #647 — 「HwpUnitChar」 갈래(hp:case) 밖의 HWPUNIT 값은 HWP5 이진과 같은 2배 단위다(아래 여백과 같은 규칙).
            // 비율(PERCENT)은 두 갈래가 같다.
            ps.line_spacing_value = if ps.line_spacing_type == LineSpacingType::Percent {
                v
            } else {
                legacy_half_unit(elem, ls, v)
            };
            // #557: 0% 는 「값 없음」이 아니다 — 한글은 다음 줄을 같은 자리에 둔다.
            ps.zero_line_spacing = v == 0 && ps.line_spacing_type == LineSpacingType::Percent;
        }
    }
    // 줄 나눔 기준 + 문단 앞에서 쪽 나누기 (`<hh:breakSetting .../>`).
    //
    // 주의: 한컴 HWPX 의 `breakNonLatinWord` 는 OWPML 스키마 영문명과 **반대로** 동작한다
    // (한컴 PDF 18쌍 및 코퍼스 저장 lineseg 실측 · 상류 rhwp #2169/#2185 확인):
    // - `BREAK_WORD` → 어절 단위(`LineBreakNonLatin::KeepWord`, HWP5 attr1 bit7 = 0; Skeleton 바탕글도 이 값)
    // - `KEEP_WORD`  → 글자 단위(`LineBreakNonLatin::BreakWord`, HWP5 attr1 bit7 = 1)
    // `breakLatinWord` 는 영문명 그대로다(`KEEP_WORD` / `HYPHENATION` / `BREAK_WORD`).
    // 속성 없음 · 모르는 값은 기본값(`KeepWord`)으로 둔다.
    if let Some((b0, b1)) = tag_range(elem, "<hh:breakSetting") {
        let tag = &elem[b0..b1];
        let on = |name| matches!(first_attr(tag, name), Some("1") | Some("true"));
        ps.widow_orphan = on("widowOrphan");
        ps.keep_with_next = on("keepWithNext");
        ps.keep_lines = on("keepLines");
        ps.page_break_before = on("pageBreakBefore");
        ps.break_latin = match first_attr(tag, "breakLatinWord") {
            Some("KEEP_WORD") => LineBreakLatin::KeepWord,
            Some("HYPHENATION") => LineBreakLatin::Hyphenation,
            Some("BREAK_WORD") => LineBreakLatin::BreakWord,
            // 미기재 또는 코퍼스 밖 모르는 값은 기본값(KeepWord).
            _ => LineBreakLatin::KeepWord,
        };
        ps.break_non_latin = match first_attr(tag, "breakNonLatinWord") {
            Some("BREAK_WORD") => LineBreakNonLatin::KeepWord,
            Some("KEEP_WORD") => LineBreakNonLatin::BreakWord,
            // 미기재 또는 코퍼스 밖 모르는 값은 기본값(KeepWord).
            _ => LineBreakNonLatin::KeepWord,
        };
    }
    if let Some(m) = elem.find("<hh:margin>") {
        let seg = &elem[m..];
        let v = |name| legacy_half_unit(elem, m, hc_value(seg, name).unwrap_or(0));
        ps.indent = v("intent");
        ps.left_margin = v("left");
        ps.right_margin = v("right");
        ps.space_before = v("prev");
        ps.space_after = v("next");
    }
    if let Some(b) = elem.find("<hh:border ") {
        if let Some(bf) = first_attr(&elem[b..], "borderFillIDRef").and_then(|v| v.parse().ok()) {
            ps.border_fill_id = bf;
        }
    }
    ps
}

/// #647 — 문단 여백 · 고정 줄 간격(HWPUNIT)의 단위. 한컴은 `<hp:switch>` 의 `hp:case`(2016 HwpUnitChar)에 실값 V 를,
/// 레거시 `hp:default` 에 HWP5 이진과 같은 2V 를 적는다([`build_switch`] 와 같은 규칙). `hp:switch` 없이 `<hh:margin>` 만 둔
/// 파일(한컴이 아닌 도구가 만든 HWPX)도 레거시 쪽 2V 다 — 한컴은 그 값을 반으로 읽는다: 비공개 보도자료 한 건에서
/// `next="600"` 문단 다음 문단이 저장 줄로 300 아래에 있다(상류 rhwp 도 `hp:case` 밖의 값을 2배 단위로 읽는다).
/// `pos` 가 `hp:case` 안이면 `value` 그대로, 밖이면 반.
fn legacy_half_unit(elem: &str, pos: usize, value: i32) -> i32 {
    let before = &elem[..pos];
    // 실값 V 는 `HwpUnitChar` 이름공간을 요구하는 `hp:case` 안에만 있다(다른 case 는 레거시 쪽으로 본다 — 상류 rhwp 와 같은 판정).
    let open = match (before.rfind("<hp:case"), before.rfind("</hp:case>")) {
        (Some(open), Some(close)) if open > close => Some(open),
        (Some(open), None) => Some(open),
        _ => None,
    };
    let in_case = open.is_some_and(|open| {
        let tag_end = before[open..].find('>').map_or(before.len(), |e| open + e);
        before[open..tag_end].contains("HwpUnitChar")
    });
    if in_case {
        value
    } else {
        value / 2
    }
}

/// Value of the first `<hc:{name} value="N"…` in `seg`.
fn hc_value(seg: &str, name: &str) -> Option<i32> {
    let pat = format!("<hc:{name} value=\"");
    let s = seg.find(&pat)? + pat.len();
    let e = seg[s..].find('"')? + s;
    seg[s..e].parse().ok()
}

/// The first `<hh:paraPr …>…</hh:paraPr>` element in header.xml (trailing space avoids matching
/// the `<hh:paraProperties>` container).
pub fn default_para_pr(header: &str) -> Option<&str> {
    element(header, "<hh:paraPr ", "</hh:paraPr>")
}

/// A resolved entry from the `<hh:styles>` pool.
#[derive(Clone, Debug)]
pub struct StyleRef {
    pub id: String,
    pub para_pr: String,
    pub char_pr: String,
}

/// Parse the `<hh:styles>` pool into a name→StyleRef map, keyed by BOTH `name` and `engName`
/// (so "개요 1" and "Outline 1" both resolve). Applying a named style = referencing these ids.
pub fn parse_styles(header: &str) -> std::collections::BTreeMap<String, StyleRef> {
    let mut map = std::collections::BTreeMap::new();
    let Some(seg) = element(header, "<hh:styles", "</hh:styles>") else {
        return map;
    };
    let mut idx = 0;
    while let Some(p) = seg[idx..].find("<hh:style ") {
        let start = idx + p;
        let end = seg[start..]
            .find("/>")
            .map(|e| start + e + 2)
            .unwrap_or(seg.len());
        let tag = &seg[start..end];
        idx = end;
        let (Some(id), Some(para), Some(chr)) = (
            first_attr(tag, "id"),
            first_attr(tag, "paraPrIDRef"),
            first_attr(tag, "charPrIDRef"),
        ) else {
            continue;
        };
        let sref = StyleRef {
            id: id.to_string(),
            para_pr: para.to_string(),
            char_pr: chr.to_string(),
        };
        for key in [first_attr(tag, "name"), first_attr(tag, "engName")]
            .into_iter()
            .flatten()
        {
            if !key.is_empty() {
                map.insert(key.to_string(), sref.clone());
            }
        }
    }
    map
}

/// The `<hh:borderFill id="{id}">…</hh:borderFill>` element with the given id (to clone for shading).
pub fn border_fill_by_id(header: &str, id: &str) -> Option<String> {
    let needle = format!("<hh:borderFill id=\"{id}\"");
    let start = header.find(&needle)?;
    let end = header[start..].find("</hh:borderFill>")? + start + "</hh:borderFill>".len();
    Some(header[start..end].to_string())
}

/// Synthesize a shaded `<hh:borderFill>` by cloning `base` (a bordered cell fill) and inserting a
/// `<hc:fillBrush>` with the requested face color — so a cell can have both borders and a background.
pub fn synthesize_border_fill(base: &str, new_id: u64, shade: Color) -> String {
    synthesize_border_fill_full(base, new_id, &[None; 4], None, Some(shade), None)
}

/// OWPML border `type` token for a renderable [`LineStyle`] — the inverse of the .hwp lift's
/// collapse (`hwp-rhwp` `lift_line_style`). Exotic HWP strokes (wave/3D/dash-dot …) were already
/// collapsed to `Solid` at lift, so they re-emit as `SOLID` — same honesty as the render.
pub fn border_type_token(style: LineStyle) -> &'static str {
    match style {
        LineStyle::None => "NONE",
        LineStyle::Solid => "SOLID",
        LineStyle::Dashed => "DASH",
        LineStyle::Dotted => "DOT",
        // rhwp's HWPX parser accepts DOUBLE_SLIM|DOUBLE → Double; Hancom writes DOUBLE_SLIM.
        LineStyle::Double => "DOUBLE_SLIM",
    }
}

/// Nearest OWPML border `width` string for a lifted stroke width in device px. The 16 spec widths
/// (표 28, mm) pair 1:1 with the px table the lift converts through (`border_width_to_px`), so this
/// is its inverse — EXCEPT the lift's 0.5px hairline floor collapses index 0 (0.1 mm → 0.4px) into
/// index 1 (0.12 mm → 0.5px): a 0.1 mm hairline re-emits as the visually identical 0.12 mm.
pub fn border_width_token(width_px: f64) -> &'static str {
    const WIDTHS: [(f64, &str); 16] = [
        (0.4, "0.1 mm"),
        (0.5, "0.12 mm"),
        (0.6, "0.15 mm"),
        (0.75, "0.2 mm"),
        (1.0, "0.25 mm"),
        (1.1, "0.3 mm"),
        (1.5, "0.4 mm"),
        (1.9, "0.5 mm"),
        (2.3, "0.6 mm"),
        (2.6, "0.7 mm"),
        (3.8, "1.0 mm"),
        (5.7, "1.5 mm"),
        (7.6, "2.0 mm"),
        (11.3, "3.0 mm"),
        (15.1, "4.0 mm"),
        (18.9, "5.0 mm"),
    ];
    let mut best = WIDTHS[0].1;
    let mut best_d = f64::INFINITY;
    for (px, tok) in WIDTHS {
        let d = (px - width_px).abs();
        if d < best_d {
            best_d = d;
            best = tok;
        }
    }
    best
}

/// Synthesize a full `<hh:borderFill>` (issue 054, F2): clone `base` (a Hancom-authored bordered
/// fill, so child order/required attrs are valid), patch each `Some` edge's
/// `<hh:leftBorder|rightBorder|topBorder|bottomBorder type=".." width=".." color=".."/>`
/// (edge order `[left, right, top, bottom]`, mirroring `Cell::borders`), and set the fill: `Some`
/// shade → replace-or-insert a `<hc:fillBrush>`; `None` → leave the base's fill untouched. A `None`
/// edge inherits the base's edge (unspecified ≠ 선없음 — 선없음 arrives as `LineStyle::None` → NONE).
pub fn synthesize_border_fill_full(
    base: &str,
    new_id: u64,
    edges: &[Option<CellEdge>; 4],
    diagonal: Option<&CellDiagonal>,
    shade: Option<Color>,
    image: Option<&str>,
) -> String {
    let mut s = set_attr(base, "id", &new_id.to_string());
    // The base is some other cell's fill: its own diagonal must not come along.
    let rays = diagonal.map_or([0, 0], |d| d.rays);
    for (child, rays) in ["slash", "backSlash"].into_iter().zip(rays) {
        s = set_diagonal_direction(&s, child, diagonal_rays_token(rays));
    }
    if let Some(d) = diagonal {
        if !s.contains("<hh:diagonal") {
            let at = s
                .find("<hc:fillBrush")
                .or_else(|| s.rfind("</hh:borderFill>"))
                .unwrap_or(s.len());
            s.insert_str(
                at,
                "<hh:diagonal type=\"SOLID\" width=\"0.1 mm\" color=\"#000000\"/>",
            );
        }
        s = set_border_child(
            &s,
            "diagonal",
            "SOLID",
            border_width_token(d.width_px),
            &d.color.to_hex(),
        );
    }
    const CHILD: [&str; 4] = ["leftBorder", "rightBorder", "topBorder", "bottomBorder"];
    for (i, edge) in edges.iter().enumerate() {
        let Some(e) = edge else { continue };
        s = set_border_child(
            &s,
            CHILD[i],
            border_type_token(e.style),
            border_width_token(e.width_px),
            &e.color.to_hex(),
        );
    }
    if shade.is_some() || image.is_some() {
        let color = shade.map_or_else(String::new, |shade| {
            format!(
                "<hc:winBrush faceColor=\"{}\" hatchColor=\"#FF000000\" alpha=\"0\"/>",
                shade.to_hex()
            )
        });
        let brush = format!(
            "<hc:fillBrush>{color}{}</hc:fillBrush>",
            image.unwrap_or_default()
        );
        // Replace an existing fillBrush (never emit two), else insert before the close tag.
        if let (Some(a), Some(b)) = (s.find("<hc:fillBrush"), s.find("</hc:fillBrush>")) {
            let end = b + "</hc:fillBrush>".len();
            if a < end {
                s.replace_range(a..end, &brush);
            }
        } else if let Some(pos) = s.rfind("</hh:borderFill>") {
            s.insert_str(pos, &brush);
        }
    }
    s
}

/// Set the 7 per-script attrs (hangul…user) on the `<hh:{child} …/>` element inside a charPr clone
/// (ratio/spacing). No-op if the child is absent (we then inherit the base's values).
fn set_per_script_child(s: &str, child: &str, vals: &[String; 7]) -> String {
    const ATTRS: [&str; 7] = [
        "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
    ];
    let mut tag = match child_span(s, child) {
        Some((start, end)) => s[start..end].to_string(),
        None => format!("<hh:{child}/>"),
    };
    for (attr, val) in ATTRS.iter().zip(vals) {
        tag = set_open_attr(&tag, attr, val);
    }
    put_child(s, child, Some(&tag))
}

/// Set `type`/`width`/`color` on the `<hh:{child} …/>` element inside a borderFill clone. No-op if
/// the child is absent (a malformed base — we then inherit whatever the base carries).
fn set_border_child(s: &str, child: &str, ty: &str, width: &str, color: &str) -> String {
    patch_border_child(s, child, |tag| {
        let tag = set_attr(tag, "type", ty);
        let tag = set_attr(&tag, "width", width);
        set_attr(&tag, "color", color)
    })
}

/// Set the `type` of `<hh:slash>` / `<hh:backSlash>`, adding the element where a base has none and one is asked for.
fn set_diagonal_direction(s: &str, child: &str, ty: &str) -> String {
    if s.contains(&format!("<hh:{child} ")) {
        return patch_border_child(s, child, |tag| set_attr(tag, "type", ty));
    }
    let Some(open_end) = s.find('>').filter(|_| ty != "NONE") else {
        return s.to_string();
    };
    // `slash` comes first in a borderFill, `backSlash` next to it.
    let at = match (child, s.find("<hh:slash ")) {
        ("backSlash", Some(p)) => s[p..].find("/>").map_or(open_end + 1, |rel| p + rel + 2),
        _ => open_end + 1,
    };
    format!(
        "{}<hh:{child} type=\"{ty}\" Crooked=\"0\" isCounter=\"0\"/>{}",
        &s[..at],
        &s[at..]
    )
}

fn patch_border_child(s: &str, child: &str, patch: impl Fn(&str) -> String) -> String {
    let open = format!("<hh:{child}");
    let Some(p) = s.find(&open) else {
        return s.to_string();
    };
    let Some(rel) = s[p..].find("/>") else {
        return s.to_string();
    };
    let end = p + rel + 2;
    format!("{}{}{}", &s[..p], patch(&s[p..end]), &s[end..])
}

fn element<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = s.find(open)?;
    let end = s[start..].find(close)? + start + close.len();
    Some(&s[start..end])
}

/// If an element byte-identical to `fragment` **ignoring its `id`** already exists in `header`,
/// return that existing id — so a synthesized shape that matches a pool entry is REUSED instead
/// of appended (dedup, issue #003). Safe because we synthesize by cloning the same default element
/// Hancom uses, so equal formatting ⇒ equal XML modulo id. `open` is the element open delimiter
/// incl. trailing space (e.g. "<hh:charPr "); `close` e.g. "</hh:charPr>".
pub fn existing_equivalent_id(
    header: &str,
    open: &str,
    close: &str,
    fragment: &str,
) -> Option<String> {
    let target = set_attr(fragment, "id", "");
    let mut idx = 0;
    while let Some(p) = header[idx..].find(open) {
        let start = idx + p;
        let Some(rel) = header[start..].find(close) else {
            break;
        };
        let end = start + rel + close.len();
        let elem = &header[start..end];
        idx = end;
        if set_attr(elem, "id", "") == target {
            return first_attr(elem, "id").map(str::to_string);
        }
    }
    None
}

/// Largest numeric `id="N"` across `{container}` … `</{container}>` (e.g. charProperties pool).
/// New synthesized ids start above this so they never collide with existing pool entries.
pub fn max_pool_id(header: &str, container: &str) -> u64 {
    let open = format!("<hh:{container}");
    let close = format!("</hh:{container}>");
    let Some(seg) = element(header, &open, &close) else {
        return 0;
    };
    let mut max = 0u64;
    let mut idx = 0;
    while let Some(p) = seg[idx..].find("id=\"") {
        let start = idx + p + 4;
        let rest = &seg[start..];
        match rest.find('"') {
            Some(end) => {
                if let Ok(v) = rest[..end].parse::<u64>() {
                    max = max.max(v);
                }
                idx = start + end;
            }
            None => break,
        }
    }
    max
}

/// The children of `<hh:charPr>` in the order Hangul writes them.
const CHAR_PR_CHILDREN: [&str; 15] = [
    "fontRef",
    "ratio",
    "spacing",
    "relSz",
    "offset",
    "italic",
    "bold",
    "underline",
    "strikeout",
    "supscript",
    "subscript",
    "outline",
    "shadow",
    "emboss",
    "engrave",
];

/// Byte range of the `<hh:{name} …/>` child (or `<hh:{name}>…</hh:{name}>`) of an element.
fn child_span(elem: &str, name: &str) -> Option<(usize, usize)> {
    let open = format!("<hh:{name}");
    let start = elem.match_indices(&open).map(|(at, _)| at).find(|at| {
        elem[at + open.len()..].starts_with(|c: char| c == '/' || c == '>' || c.is_whitespace())
    })?;
    let gt = start + elem[start..].find('>')?;
    if elem[..gt].ends_with('/') {
        return Some((start, gt + 1));
    }
    let close = format!("</hh:{name}>");
    Some((start, gt + elem[gt..].find(&close)? + close.len()))
}

/// A `<hh:charPr>` with its `name` child replaced by `xml` — or put in at its own place when the element
/// has none (#705: a document may leave out every child but the ones it needs) — or taken out.
fn put_child(elem: &str, name: &str, xml: Option<&str>) -> String {
    let mut s = elem.to_string();
    if let Some((start, end)) = child_span(&s, name) {
        s.replace_range(start..end, xml.unwrap_or(""));
        return s;
    }
    let Some(xml) = xml else { return s };
    if let Some(open) = s.strip_suffix("/>").filter(|open| !open.contains('>')) {
        s = format!("{open}></hh:charPr>");
    }
    let place = CHAR_PR_CHILDREN.iter().position(|c| *c == name);
    let at = CHAR_PR_CHILDREN[place.map_or(CHAR_PR_CHILDREN.len(), |i| i + 1)..]
        .iter()
        .find_map(|later| child_span(&s, later))
        .map(|(start, _)| start)
        .or_else(|| s.rfind("</hh:charPr>"));
    if let Some(at) = at {
        s.insert_str(at, xml);
    }
    s
}

/// Turn a mark that is a child with a kind attribute on or off: 밑줄 `type`, 취소선 `shape`.
fn set_line_mark(elem: &str, name: &str, attr: &str, kind: Option<&str>) -> String {
    let value = kind.unwrap_or("NONE");
    match (child_span(elem, name), kind) {
        (Some((start, end)), _) => {
            let tag = set_open_attr(&elem[start..end], attr, value);
            format!("{}{tag}{}", &elem[..start], &elem[end..])
        }
        (None, None) => elem.to_string(),
        (None, Some(_)) => {
            let line = if name == "underline" {
                r#" shape="SOLID""#
            } else {
                ""
            };
            let xml = format!(r##"<hh:{name} {attr}="{value}"{line} color="#000000"/>"##);
            put_child(elem, name, Some(&xml))
        }
    }
}

/// Set an attribute of the element's own open tag, adding it when it is not there.
fn set_open_attr(elem: &str, name: &str, value: &str) -> String {
    let Some(gt) = elem.find('>') else {
        return elem.to_string();
    };
    let (open, rest) = elem.split_at(gt);
    let pat = format!(" {name}=\"");
    if open.contains(&pat) {
        return format!("{}{rest}", set_attr(open, &pat[..pat.len() - 2], value));
    }
    let (open, slash) = open.strip_suffix('/').map_or((open, ""), |o| (o, "/"));
    format!("{} {name}=\"{value}\"{slash}{rest}", open.trim_end())
}

/// Synthesize a `<hh:charPr>` for `shape` by cloning `base` (the default charPr) and patching only
/// the overridden fields; a child the base leaves out is written at its place ([`put_child`]). A `CharShape` that `is_default()` should never reach here (caller reuses the default).
pub fn synthesize_char_pr(
    base: &str,
    new_id: u64,
    shape: &CharShape,
    fontref: Option<&str>,
) -> String {
    let mut s = base.to_string();
    s = set_attr(&s, "id", &new_id.to_string());
    // #340: `base` is the header's FIRST charPr, which is not necessarily plain — a form whose charPr 0
    // is bold+italic+blue leaked those onto every synthesized run (and the dedup below then mapped the
    // synthesized shape back onto id 0). Neutralize every flag the shape carries explicitly, then
    // re-apply the shape's own values below.
    for marker in [
        "<hh:italic/>",
        "<hh:bold/>",
        "<hh:supscript/>",
        "<hh:subscript/>",
    ] {
        s = s.replace(marker, "");
    }
    s = set_line_mark(&s, "underline", "type", shape.underline.then_some("BOTTOM"));
    s = set_line_mark(&s, "strikeout", "shape", shape.strikeout.then_some("SOLID"));
    // Replace the cloned <hh:fontRef …/> with the interned font's reference, if a font was requested.
    if fontref.is_some() {
        s = put_child(&s, "fontRef", fontref);
    }
    if shape.height != 0 {
        s = set_open_attr(&s, "height", &shape.height.to_string());
    }
    // 장평/자간 (fidelity #8/#9's EMIT half — the .hwp lift already captures them; 054's round-trip
    // page-preservation needs them re-emitted): dense gov-doc tables compress text to ratio 90–98 /
    // spacing −5…−12, and dropping these over-wraps cell text on reopen → extra pages. A 0 ratio
    // slot means "uncaptured" → the neutral 100 (base value); spacing 0 is itself neutral.
    // 장평 · 자간 · 상대 크기 · 글자 위치, always the shape's own: a base that is narrowed or tightened (the header's
    // first charPr need not be plain) must not leak into a shape that is neither (#705). A 0 ratio slot means
    // "uncaptured" → the neutral 100. A neutral row the base does not have is left out.
    let percent = |v: [u8; 7]| v.map(|v| if v == 0 { 100 } else { i32::from(v) });
    let signed = |v: [i8; 7]| v.map(i32::from);
    for (child, vals, neutral) in [
        ("ratio", percent(shape.ratio.0), 100),
        ("spacing", signed(shape.spacing.0), 0),
        ("relSz", percent(shape.rel_size.0), 100),
        ("offset", signed(shape.offset.0), 0),
    ] {
        if vals.iter().any(|v| *v != neutral) || child_span(&s, child).is_some() {
            s = set_per_script_child(&s, child, &vals.map(|v| v.to_string()));
        }
    }
    // Always the shape's own color — `base` may be a blue/red guidance charPr (#340).
    s = set_open_attr(&s, "textColor", &shape.text_color.to_hex());
    if shape.shade_color != Color::default() {
        s = set_open_attr(&s, "shadeColor", &shape.shade_color.to_hex());
    }
    if shape.italic {
        s = put_child(&s, "italic", Some("<hh:italic/>"));
    }
    if shape.bold {
        s = put_child(&s, "bold", Some("<hh:bold/>"));
    }
    // Mutually exclusive — superscript wins if both are set.
    if shape.superscript {
        s = put_child(&s, "supscript", Some("<hh:supscript/>"));
    } else if shape.subscript {
        s = put_child(&s, "subscript", Some("<hh:subscript/>"));
    }
    s
}

/// OWPML horizontal-align token for a `HorizontalAlign` (None = Justify, treated as "inherit").
fn align_token(a: HorizontalAlign) -> Option<&'static str> {
    match a {
        HorizontalAlign::Justify => None, // inherit the base paragraph's alignment
        HorizontalAlign::Left => Some("LEFT"),
        HorizontalAlign::Right => Some("RIGHT"),
        HorizontalAlign::Center => Some("CENTER"),
        HorizontalAlign::Distribute => Some("DISTRIBUTE"),
        HorizontalAlign::DistributeSpace => Some("DISTRIBUTE_SPACE"),
    }
}

/// Synthesize a `<hh:paraPr>` for `shape` by cloning `base` (the default paraPr): patch id +
/// alignment, then REBUILD the `<hp:switch>` margin/lineSpacing block. Hancom stores margins
/// twice — `hp:case` carries value V and `hp:default` carries **2V** (verified across the corpus:
/// left 7000→14000, intent -1310→-2620) — while PERCENT lineSpacing is identical in both branches.
pub fn synthesize_para_pr(base: &str, new_id: u64, shape: &ParaShape) -> String {
    let mut s = base.to_string();
    s = set_attr(&s, "id", &new_id.to_string());
    if let Some(tok) = align_token(shape.align) {
        // <hh:align horizontal="LEFT" …> — replace the horizontal value.
        if let Some(p) = s.find("<hh:align") {
            let seg = set_attr(&s[p..], "horizontal", tok);
            s = format!("{}{}", &s[..p], seg);
        }
    }
    let latin_tok = break_latin_token(shape.break_latin);
    let non_latin_tok = break_non_latin_token(shape.break_non_latin);
    let page_flags = [
        ("widowOrphan", shape.widow_orphan),
        ("keepWithNext", shape.keep_with_next),
        ("keepLines", shape.keep_lines),
        ("pageBreakBefore", shape.page_break_before),
    ];
    if let Some((b0, b1)) = tag_range(&s, "<hh:breakSetting") {
        let mut tag = set_tag_attr(&s[b0..b1], "breakLatinWord", latin_tok);
        tag = set_tag_attr(&tag, "breakNonLatinWord", non_latin_tok);
        for (name, on) in page_flags {
            tag = set_tag_attr(&tag, name, if on { "1" } else { "0" });
        }
        s = splice_tag(&s, b0, b1, &tag);
    } else if shape.break_latin != LineBreakLatin::KeepWord
        || shape.break_non_latin != LineBreakNonLatin::KeepWord
        || page_flags.iter().any(|(_, on)| *on)
    {
        // OWPML 순서: <hh:heading/> (없으면 <hh:align/>, 없으면 여는 태그) 바로 뒤.
        let flags: String = page_flags
            .iter()
            .map(|(name, on)| format!(" {name}=\"{}\"", u8::from(*on)))
            .collect();
        let el = format!(
            "<hh:breakSetting breakLatinWord=\"{latin_tok}\" breakNonLatinWord=\"{non_latin_tok}\"{flags} lineWrap=\"BREAK\"/>"
        );
        let at = tag_range(&s, "<hh:heading")
            .or_else(|| tag_range(&s, "<hh:align"))
            .map(|(_, e)| e)
            .unwrap_or_else(|| s.find('>').map_or(s.len(), |i| i + 1));
        s.insert_str(at, &el);
    }
    // Effective line spacing: override (PERCENT, value) if set, else keep the base's.
    let (ls_type, ls_val) = base_line_spacing(base);
    // The IR's own line-spacing type wins — forcing PERCENT wrote a FIXED 1600 HWPUNIT pitch as
    // "1600 %" (#466 follow-up: HWP5 forms with fixed spacing would have exploded in Hancom).
    let (ls_type, ls_val) = if shape.line_spacing_value > 0 {
        (
            line_spacing_token(shape.line_spacing_type).to_string(),
            shape.line_spacing_value,
        )
    } else {
        (ls_type, ls_val)
    };
    let switch = build_switch(shape, &ls_type, ls_val);
    // Replace the existing <hp:switch>…</hp:switch> with the rebuilt one.
    if let (Some(a), Some(b)) = (s.find("<hp:switch>"), s.find("</hp:switch>")) {
        let end = b + "</hp:switch>".len();
        s = format!("{}{}{}", &s[..a], switch, &s[end..]);
    }
    s
}

/// The `<hh:paraPr id="{id}">…</hh:paraPr>` element with the given id (#483 — the original shape a
/// derived paraPr is cloned from).
pub fn para_pr_by_id(header: &str, id: &str) -> Option<String> {
    let needle = format!("<hh:paraPr id=\"{id}\"");
    let start = header.find(&needle)?;
    let end = header[start..].find("</hh:paraPr>")? + start + "</hh:paraPr>".len();
    Some(header[start..end].to_string())
}

/// #483 — a paraPr DERIVED from `original` (an existing `<hh:paraPr>` element): the same element with
/// `id` replaced and ONLY the attributes `patch` names changed — 번호/글머리표(`hh:heading`), 탭, 테두리,
/// 여백 and the break settings the patch leaves alone stay byte-identical. A missing child element is
/// added in OWPML order (align → heading → breakSetting), never re-synthesized from the default.
pub fn derive_para_pr(original: &str, new_id: u64, patch: &ParaShapePatch) -> String {
    let mut s = set_attr(original, "id", &new_id.to_string());
    let bit = |v: bool| if v { "1" } else { "0" };
    if let Some(a) = patch.align {
        let tok = align_token_exact(a);
        s = match tag_range(&s, "<hh:align") {
            Some((a0, a1)) => splice_tag(&s, a0, a1, &set_tag_attr(&s[a0..a1], "horizontal", tok)),
            None => insert_after_open(
                &s,
                &format!("<hh:align horizontal=\"{tok}\" vertical=\"BASELINE\"/>"),
            ),
        };
    }
    let breaks = [
        ("widowOrphan", patch.widow_orphan),
        ("keepWithNext", patch.keep_with_next),
        ("pageBreakBefore", patch.page_break_before),
    ];
    if breaks.iter().any(|(_, v)| v.is_some()) {
        let (b0, b1) = match tag_range(&s, "<hh:breakSetting") {
            Some(r) => r,
            None => {
                // OWPML order: after <hh:heading/> (else <hh:align/>, else the open tag).
                // 한컴 HWPX 기본 어절 단위(`LineBreakNonLatin::KeepWord`)는 `breakNonLatinWord="BREAK_WORD"`.
                let el = "<hh:breakSetting breakLatinWord=\"KEEP_WORD\" breakNonLatinWord=\"BREAK_WORD\" widowOrphan=\"0\" keepWithNext=\"0\" keepLines=\"0\" pageBreakBefore=\"0\" lineWrap=\"BREAK\"/>";
                let at = tag_range(&s, "<hh:heading")
                    .or_else(|| tag_range(&s, "<hh:align"))
                    .map(|(_, e)| e)
                    .unwrap_or_else(|| s.find('>').map_or(s.len(), |i| i + 1));
                s.insert_str(at, el);
                (at, at + el.len())
            }
        };
        let mut tag = s[b0..b1].to_string();
        for (name, v) in breaks {
            if let Some(v) = v {
                tag = set_tag_attr(&tag, name, bit(v));
            }
        }
        s = splice_tag(&s, b0, b1, &tag);
    }
    if let Some(pct) = patch.line_spacing_pct {
        // Every `<hh:lineSpacing>` (hp:case AND hp:default): PERCENT is identical in both branches.
        let mut from = 0;
        let mut seen = false;
        while let Some(rel) = s[from..].find("<hh:lineSpacing") {
            let a0 = from + rel;
            let Some(a1) = s[a0..].find('>').map(|i| a0 + i + 1) else {
                break;
            };
            let mut tag = set_tag_attr(&s[a0..a1], "type", "PERCENT");
            tag = set_tag_attr(&tag, "value", &pct.to_string());
            s = splice_tag(&s, a0, a1, &tag);
            from = a0 + tag.len();
            seen = true;
        }
        if !seen {
            let el = format!("<hh:lineSpacing type=\"PERCENT\" value=\"{pct}\" unit=\"HWPUNIT\"/>");
            let at = s
                .find("<hh:border ")
                .or_else(|| s.rfind("</hh:paraPr>"))
                .unwrap_or(s.len());
            s.insert_str(at, &el);
        }
    }
    match patch.checked {
        Some(checked) => set_checked(&s, checked),
        None => s,
    }
}

/// OWPML `hh:align@horizontal` token, JUSTIFY included (a derived paraPr states every value it sets).
fn align_token_exact(a: HorizontalAlign) -> &'static str {
    align_token(a).unwrap_or("JUSTIFY")
}

/// `[start, end)` of the first `<{open}` start tag in `s` (through its `>`), exact tag name only.
fn tag_range(s: &str, open: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(rel) = s[from..].find(open) {
        let a0 = from + rel;
        let after = &s[a0 + open.len()..];
        if after.starts_with([' ', '/', '>', '\t', '\r', '\n']) {
            let a1 = s[a0..].find('>')? + a0 + 1;
            return Some((a0, a1));
        }
        from = a0 + open.len();
    }
    None
}

fn splice_tag(s: &str, a0: usize, a1: usize, tag: &str) -> String {
    format!("{}{}{}", &s[..a0], tag, &s[a1..])
}

/// Insert `el` right after the element's own open tag.
fn insert_after_open(s: &str, el: &str) -> String {
    let at = s.find('>').map_or(s.len(), |i| i + 1);
    format!("{}{}{}", &s[..at], el, &s[at..])
}

/// Set attribute `name` inside ONE start tag (` name="…"` — whole name only), adding it before the
/// closing `>`/`/>` when absent.
pub(crate) fn set_tag_attr(tag: &str, name: &str, val: &str) -> String {
    let pat = format!(" {name}=\"");
    if let Some(p) = tag.find(&pat) {
        let vs = p + pat.len();
        if let Some(rel) = tag[vs..].find('"') {
            return format!("{}{}{}", &tag[..vs], val, &tag[vs + rel..]);
        }
    }
    let close = if tag.ends_with("/>") {
        tag.len() - 2
    } else {
        tag.len().saturating_sub(1)
    };
    format!("{} {name}=\"{val}\"{}", &tag[..close], &tag[close..])
}

/// OWPML `hh:lineSpacing@type` token for our [`LineSpacingType`] (inverse of [`parse_para_pr`]).
fn line_spacing_token(t: LineSpacingType) -> &'static str {
    match t {
        LineSpacingType::Percent => "PERCENT",
        LineSpacingType::Fixed => "FIXED",
        LineSpacingType::BetweenLines => "BETWEEN_LINES",
        LineSpacingType::AtLeast => "AT_LEAST",
    }
}

/// OWPML `hh:breakSetting@breakLatinWord` token (inverse of [`parse_para_pr`]).
fn break_latin_token(b: LineBreakLatin) -> &'static str {
    match b {
        LineBreakLatin::KeepWord => "KEEP_WORD",
        LineBreakLatin::Hyphenation => "HYPHENATION",
        LineBreakLatin::BreakWord => "BREAK_WORD",
    }
}

/// OWPML `hh:breakSetting@breakNonLatinWord` token (inverse of [`parse_para_pr`]).
/// 한컴 HWPX 역전 규약: `KeepWord`(어절) → `"BREAK_WORD"`, `BreakWord`(글자) → `"KEEP_WORD"`.
fn break_non_latin_token(b: LineBreakNonLatin) -> &'static str {
    match b {
        LineBreakNonLatin::KeepWord => "BREAK_WORD",
        LineBreakNonLatin::BreakWord => "KEEP_WORD",
    }
}

/// Read the base paraPr's first `<hh:lineSpacing type=".." value="..">` (default PERCENT/130).
fn base_line_spacing(base: &str) -> (String, i32) {
    if let Some(p) = base.find("<hh:lineSpacing") {
        let seg = &base[p..];
        let t = first_attr(seg, "type").unwrap_or("PERCENT").to_string();
        let v = first_attr(seg, "value")
            .and_then(|v| v.parse().ok())
            .unwrap_or(130);
        // #647 — 비율이 아닌 값은 HWPUNIT: `hp:case` 밖(레거시 · switch 없는 파일)이면 2V 라 반으로 읽는다(`parse_para_pr` 와 같은 규칙).
        // 그대로 두면 `build_switch` 가 case 에 2V · default 에 4V 를 적어 줄 간격이 두 배가 된다.
        let v = if t == "PERCENT" {
            v
        } else {
            legacy_half_unit(base, p, v)
        };
        return (t, v);
    }
    ("PERCENT".to_string(), 130)
}

/// Build `<hp:switch>` with margins V in `hp:case` and 2V in `hp:default`. A non-PERCENT
/// lineSpacing value is HWPUNIT too, so it doubles with the margins; PERCENT is identical in both.
///
/// IR 값은 HWPUNIT(1배)다. 한컴은 `hp:case`(2016 HwpUnitChar)에 실값 V 를, 레거시 `hp:default` 에
/// HWP5 이진과 같은 2V 를 남긴다(코퍼스: left 7000→14000, intent −1310→−2620; rhwp 주석: FIXED
/// 1560→3120). 한컴독스는 `hp:case` 를 읽는다 — 여기에 2배 값이 들어가면 여백이 두 배가 된다(#466).
fn build_switch(shape: &ParaShape, ls_type: &str, ls_val: i32) -> String {
    let (i, l, r, p, n) = (
        shape.indent,
        shape.left_margin,
        shape.right_margin,
        shape.space_before,
        shape.space_after,
    );
    let margin = |k: i32| {
        format!(
            "<hh:margin><hc:intent value=\"{}\" unit=\"HWPUNIT\"/><hc:left value=\"{}\" unit=\"HWPUNIT\"/><hc:right value=\"{}\" unit=\"HWPUNIT\"/><hc:prev value=\"{}\" unit=\"HWPUNIT\"/><hc:next value=\"{}\" unit=\"HWPUNIT\"/></hh:margin>",
            i * k, l * k, r * k, p * k, n * k
        )
    };
    let ls = |k: i32| {
        let v = if ls_type == "PERCENT" {
            ls_val
        } else {
            ls_val * k
        };
        format!("<hh:lineSpacing type=\"{ls_type}\" value=\"{v}\" unit=\"HWPUNIT\"/>")
    };
    format!(
        "<hp:switch><hp:case hp:required-namespace=\"http://www.hancom.co.kr/hwpml/2016/HwpUnitChar\">{}{}</hp:case><hp:default>{}{}</hp:default></hp:switch>",
        margin(1),
        ls(1),
        margin(2),
        ls(2)
    )
}

/// First occurrence of `name="…"` in `s`.
fn first_attr<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let start = s.find(&pat)? + pat.len();
    let rest = &s[start..];
    rest.find('"').map(|end| &rest[..end])
}

/// Set attribute `name`'s value (its first occurrence) to `val`, returning the new string.
/// (The charPr/paraPr element's own attrs precede any child, so "first" targets the element.)
/// Returns the input unchanged if `name` is absent (so callers must ensure the attr exists).
pub(crate) fn set_attr(s: &str, name: &str, val: &str) -> String {
    let pat = format!("{name}=\"");
    if let Some(p) = s.find(&pat) {
        let vstart = p + pat.len();
        if let Some(rel_end) = s[vstart..].find('"') {
            let vend = vstart + rel_end;
            let mut out = String::with_capacity(s.len() + val.len());
            out.push_str(&s[..vstart]);
            out.push_str(val);
            out.push_str(&s[vend..]);
            return out;
        }
    }
    s.to_string()
}

/// The 7 OWPML script classes: (fontface `lang`, `fontRef` attribute name), in fontRef order.
const FONT_LANGS: [(&str, &str); 7] = [
    ("HANGUL", "hangul"),
    ("LATIN", "latin"),
    ("HANJA", "hanja"),
    ("JAPANESE", "japanese"),
    ("OTHER", "other"),
    ("SYMBOL", "symbol"),
    ("USER", "user"),
];

/// Ensure font `family` exists in all 7 `<hh:fontface>` pools (reuse by name, else clone an
/// existing `<hh:font>` as a template and append with a fresh id + bumped `fontCnt`), returning
/// the patched header + the per-script `<hh:fontRef …/>` element that references it. `fontfaces`
/// itemCnt stays 7 (no new fontface lang); only each pool's `fontCnt` grows.
pub fn intern_font(header: &str, family: &str) -> (String, String) {
    let mut out = header.to_string();
    let mut refs = Vec::with_capacity(7);
    for (lang, attr) in FONT_LANGS {
        let (next, id) = ensure_font_in_lang(&out, lang, family);
        out = next;
        refs.push(format!("{attr}=\"{id}\""));
    }
    (out, format!("<hh:fontRef {}/>", refs.join(" ")))
}

/// Per-script font interning: for each slot (Hangul..User, aligned with `FONT_LANGS`) that names a
/// font, intern it into THAT language's `<hh:fontface>` pool; slots that are `None`/absent keep
/// `base_charpr`'s existing fontRef value for that language. Returns the patched header + the full
/// `<hh:fontRef …/>` to substitute — so Hangul/Latin/Hanja keep distinct faces instead of one family
/// forced onto all scripts (the limitation of [`intern_font`]).
pub fn intern_fonts(header: &str, fonts: &[Option<String>], base_charpr: &str) -> (String, String) {
    let base_ref = element(base_charpr, "<hh:fontRef", "/>").unwrap_or("");
    let mut out = header.to_string();
    let mut refs = Vec::with_capacity(7);
    for (i, (lang, attr)) in FONT_LANGS.iter().enumerate() {
        let id = match fonts.get(i).and_then(|f| f.as_deref()) {
            Some(name) if !name.is_empty() => {
                let (next, id) = ensure_font_in_lang(&out, lang, name);
                out = next;
                id.to_string()
            }
            // No font requested for this script → keep the base charPr's existing fontRef id.
            _ => first_attr(base_ref, attr).unwrap_or("0").to_string(),
        };
        refs.push(format!("{attr}=\"{id}\""));
    }
    (out, format!("<hh:fontRef {}/>", refs.join(" ")))
}

/// Within the `<hh:fontface lang="{lang}">` pool: return the id of an existing `face="{family}"`,
/// else clone the pool's first `<hh:font>…</hh:font>` as a template (new id = fontCnt), append it,
/// bump fontCnt, and return the new id. Returns id 0 (a safe fallback) if the pool is malformed.
fn ensure_font_in_lang(header: &str, lang: &str, family: &str) -> (String, u64) {
    let open = format!("<hh:fontface lang=\"{lang}\"");
    let Some(fstart) = header.find(&open) else {
        return (header.to_string(), 0);
    };
    let Some(rel) = header[fstart..].find("</hh:fontface>") else {
        return (header.to_string(), 0);
    };
    let fend = fstart + rel; // position of </hh:fontface>
    let seg = &header[fstart..fend];

    // 1. reuse an existing font with this face name.
    if let Some(np) = seg.find(&format!("face=\"{family}\"")) {
        if let Some(idp) = seg[..np].rfind("id=\"") {
            let s = idp + 4;
            if let Some(e) = seg[s..].find('"') {
                if let Ok(id) = seg[s..s + e].parse::<u64>() {
                    return (header.to_string(), id);
                }
            }
        }
    }

    // 2. clone the first <hh:font …>…</hh:font> as a template; patch its id + face.
    let Some(ts) = seg.find("<hh:font ") else {
        return (header.to_string(), 0);
    };
    let Some(te_rel) = seg[ts..].find("</hh:font>") else {
        return (header.to_string(), 0);
    };
    let template = &seg[ts..ts + te_rel + "</hh:font>".len()];
    let new_id = first_attr(seg, "fontCnt")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let cloned = set_attr(
        &set_attr(template, "id", &new_id.to_string()),
        "face",
        family,
    );

    // Build the new header: insert cloned font before </hh:fontface>, bump this pool's fontCnt.
    let mut new_seg = String::with_capacity(seg.len() + cloned.len());
    new_seg.push_str(seg);
    new_seg.push_str(&cloned);
    let new_seg = bump_attr(&new_seg, "fontCnt", 1);
    let mut out = String::with_capacity(header.len() + cloned.len());
    out.push_str(&header[..fstart]);
    out.push_str(&new_seg);
    out.push_str(&header[fend..]);
    (out, new_id)
}

/// Bump the first numeric `name="N"` by `delta`.
fn bump_attr(s: &str, name: &str, delta: i64) -> String {
    let pat = format!("{name}=\"");
    if let Some(p) = s.find(&pat) {
        let vs = p + pat.len();
        if let Some(rel) = s[vs..].find('"') {
            if let Ok(n) = s[vs..vs + rel].parse::<i64>() {
                return format!("{}{}{}", &s[..vs], n + delta, &s[vs + rel..]);
            }
        }
    }
    s.to_string()
}

/// Patch a section's page setup in-place: `<hp:pagePr>` width/height + the page `<hp:margin>`
/// **여섯 여백 전부**(left/right/top/bottom + header/footer/gutter). Used for `Op::SetPageLayout`; the
/// rest of the secPr (grid, footnote/endnote prefs, columns) is preserved verbatim.
///
/// 머리말/꼬리말/제본 여백까지 쓰는 이유(이슈 074): 본문 상자는 `height − (top+header) −
/// (bottom+footer)` 라, 이 셋을 스켈레톤 기본값(header/footer=4252)으로 두면 원본이 2834 인 문서가
/// 왕복 후 본문 2836 HWPUNIT 만큼 짧아져 **무편집 왕복에서 쪽수가 늘어난다**(실측 8p→11p).
pub fn patch_page(section_xml: &str, page: &PageSetup) -> String {
    let mut s = section_xml.to_string();
    // <hp:pagePr … landscape=".." width=".." height="..">. The orientation attr is load-bearing for
    // the HWP5→HWPX converter: the Skeleton stub is hardcoded landscape="WIDELY", so a portrait .hwp
    // would stay landscape unless we patch it. (HWPX-in only reaches here after a SetPageLayout,
    // which writes the full PageSetup — consistent with the width/height patch below.)
    if let Some(p) = s.find("<hp:pagePr") {
        if let Some(rel) = s[p..].find('>') {
            let end = p + rel + 1;
            let tag = set_attr(&s[p..end], "width", &page.width.to_string());
            let tag = set_attr(&tag, "height", &page.height.to_string());
            // ⚠ OWPML 토큰 의미는 직관과 반대다: 실물 한컴 저작 HWPX 26/29건이 세로 문서에
            // landscape="WIDELY"를 쓰고, H2Orestart(LibreOffice)도 NARROWLY를 가로로 해석한다 —
            // 실측: 세로 A4 .hwp 변환본이 NARROWLY로 나가면 오라클에서 가로 렌더되어 2쪽→6쪽
            // (모두의창업 양식, 2026-07-23). 파서는 토큰을 무시하고 치수로 방향을 유도하므로
            // (parse.rs §pagePr) 자체 왕복에서는 보이지 않던 외부-리더 전용 결함이었다.
            let tag = set_attr(
                &tag,
                "landscape",
                if page.landscape { "NARROWLY" } else { "WIDELY" },
            );
            s = format!("{}{}{}", &s[..p], tag, &s[end..]);
        }
    }
    // #541 — 빈 줄 감추기(`<hp:visibility hideFirstEmptyLine>`). 뼈대 secPr 은 늘 "0" 이라, `.hwp` 에서 켜진
    // 구역을 변환하면 꺼진 채 나갔다.
    if let Some(p) = s.find("<hp:visibility") {
        if let Some(rel) = s[p..].find('>') {
            let end = p + rel + 1;
            let tag = set_attr(
                &s[p..end],
                "hideFirstEmptyLine",
                if page.hide_first_empty_line { "1" } else { "0" },
            );
            s = format!("{}{}{}", &s[..p], tag, &s[end..]);
        }
    }
    // the page <hp:margin …/> (self-closing); set the four content margins.
    if let Some(p) = s.find("<hp:margin") {
        if let Some(rel) = s[p..].find("/>") {
            let end = p + rel + 2;
            let mut tag = s[p..end].to_string();
            for (name, val) in [
                ("left", page.margin_left),
                ("right", page.margin_right),
                ("top", page.margin_top),
                ("bottom", page.margin_bottom),
                ("header", page.margin_header),
                ("footer", page.margin_footer),
                ("gutter", page.margin_gutter),
            ] {
                tag = set_attr(&tag, name, &val.to_string());
            }
            s = format!("{}{}{}", &s[..p], tag, &s[end..]);
        }
    }
    s
}

/// Insert `fragments` before `</hh:{container}>` and bump that pool's `itemCnt` by `added`.
/// Returns the patched header.xml. No-op (clone) if the container/itemCnt isn't found.
pub fn patch_pool(header: &str, container: &str, fragments: &str, added: usize) -> String {
    if added == 0 || fragments.is_empty() {
        return header.to_string();
    }
    let close = format!("</hh:{container}>");
    let mut s = match header.find(&close) {
        Some(pos) => {
            let mut o = String::with_capacity(header.len() + fragments.len());
            o.push_str(&header[..pos]);
            o.push_str(fragments);
            o.push_str(&header[pos..]);
            o
        }
        None => header.to_string(),
    };
    // bump itemCnt on the <hh:{container} … itemCnt="N"> opening tag
    let open = format!("<hh:{container}");
    if let Some(op) = s.find(&open) {
        if let Some(ic) = s[op..].find("itemCnt=\"") {
            let vstart = op + ic + "itemCnt=\"".len();
            if let Some(rel_end) = s[vstart..].find('"') {
                let vend = vstart + rel_end;
                if let Ok(n) = s[vstart..vend].parse::<usize>() {
                    let mut o = String::with_capacity(s.len() + 2);
                    o.push_str(&s[..vstart]);
                    o.push_str(&(n + added).to_string());
                    o.push_str(&s[vend..]);
                    s = o;
                }
            }
        }
    }
    s
}

/// #481 — the header's own `<hh:charPr>` element with id `id` (self-closing or with children), so an
/// edit derived from that pool shape can be written as a clone of it ([`derive_char_pr`]).
pub fn char_pr_by_id(header: &str, id: u64) -> Option<&str> {
    let want = id.to_string();
    let mut idx = 0;
    while let Some(p) = header[idx..].find("<hh:charPr ") {
        let start = idx + p;
        let gt = start + header[start..].find('>')?;
        let open = &header[start..=gt];
        let end = if open.ends_with("/>") {
            gt + 1
        } else {
            start + header[start..].find("</hh:charPr>")? + "</hh:charPr>".len()
        };
        if first_attr(open, "id") == Some(want.as_str()) {
            return Some(&header[start..end]);
        }
        idx = end;
    }
    None
}

/// #481 — the `<hh:charPr>` for `shape`, an edit DERIVED from the pool shape `root` whose own element
/// is `root_xml`: the root cloned, then ONLY the fields whose value differs from the root's patched —
/// 굵게 · 기울임 표지 (rewritten in schema order only when one of them changed), 밑줄 type, 취소선
/// shape, 크기, 글자 색, 음영, and `fontRef` when the caller resolved a changed font. Everything else —
/// 장평 · 자간 · 상대 크기 · 글자 위치 · 그림자 · 테두리, and the attributes the model does not read —
/// stays the root's byte for byte, so the reopened value is the one memory holds. A shape equal to
/// the root yields the root modulo id (the caller's dedup folds it back onto the root's id).
pub fn derive_char_pr(
    root_xml: &str,
    new_id: u64,
    root: &CharShape,
    shape: &CharShape,
    fontref: Option<&str>,
) -> String {
    let mut s = set_attr(root_xml, "id", &new_id.to_string());
    if shape.height != root.height {
        s = set_open_attr(&s, "height", &shape.height.to_string());
    }
    if shape.text_color != root.text_color {
        s = set_open_attr(&s, "textColor", &shape.text_color.to_hex());
    }
    if shape.shade_color != root.shade_color {
        let v = if shape.shade_color == Color::default() {
            "none".to_string()
        } else {
            shape.shade_color.to_hex()
        };
        s = set_open_attr(&s, "shadeColor", &v);
    }
    if fontref.is_some() {
        s = put_child(&s, "fontRef", fontref);
    }
    if shape.italic != root.italic {
        s = put_child(&s, "italic", shape.italic.then_some("<hh:italic/>"));
    }
    if shape.bold != root.bold {
        s = put_child(&s, "bold", shape.bold.then_some("<hh:bold/>"));
    }
    if shape.underline != root.underline {
        s = set_line_mark(&s, "underline", "type", shape.underline.then_some("BOTTOM"));
    }
    if shape.strikeout != root.strikeout {
        s = set_line_mark(&s, "strikeout", "shape", shape.strikeout.then_some("SOLID"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #466: `hp:case` holds the IR (HWPUNIT) value, `hp:default` twice that; a FIXED line spacing
    /// keeps its type (it used to be forced to PERCENT, i.e. "1560 %") and doubles like a margin.
    #[test]
    fn para_pr_switch_keeps_hwpunit_in_case_and_fixed_line_spacing() {
        let base = r#"<hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hp:switch><hp:case hp:required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar"><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hp:case><hp:default><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hp:default></hp:switch></hh:paraPr>"#;
        let shape = ParaShape {
            left_margin: 29_407,
            indent: -1_200,
            line_spacing_type: LineSpacingType::Fixed,
            line_spacing_value: 1_560,
            ..Default::default()
        };
        let pr = synthesize_para_pr(base, 7, &shape);
        let case = &pr[pr.find("<hp:case").unwrap()..pr.find("</hp:case>").unwrap()];
        let default = &pr[pr.find("<hp:default>").unwrap()..pr.find("</hp:default>").unwrap()];
        assert!(case.contains(r#"<hc:left value="29407""#), "{case}");
        assert!(case.contains(r#"<hc:intent value="-1200""#), "{case}");
        assert!(
            case.contains(r#"<hh:lineSpacing type="FIXED" value="1560""#),
            "{case}"
        );
        assert!(default.contains(r#"<hc:left value="58814""#), "{default}");
        assert!(
            default.contains(r#"<hh:lineSpacing type="FIXED" value="3120""#),
            "{default}"
        );

        // The reader takes the case branch back to the same IR.
        let back = parse_para_pr(&pr);
        assert_eq!(back.left_margin, 29_407);
        assert_eq!(back.indent, -1_200);
        assert_eq!(back.line_spacing_type, LineSpacingType::Fixed);
        assert_eq!(back.line_spacing_value, 1_560);

        // PERCENT stays identical in both branches.
        let pct = ParaShape {
            line_spacing_value: 130,
            ..Default::default()
        };
        let pr = synthesize_para_pr(base, 8, &pct);
        assert_eq!(
            pr.matches(r#"<hh:lineSpacing type="PERCENT" value="130""#)
                .count(),
            2
        );
    }

    const BASE: &str = r##"<hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none" useFontSpace="0" useKerning="0" symMark="NONE" borderFillIDRef="2"><hh:fontRef hangul="1" latin="1" hanja="1" japanese="1" other="1" symbol="1" user="1"/><hh:ratio hangul="100" latin="100" hanja="100" japanese="100" other="100" symbol="100" user="100"/><hh:spacing hangul="0" latin="0" hanja="0" japanese="0" other="0" symbol="0" user="0"/><hh:relSz hangul="100" latin="100" hanja="100" japanese="100" other="100" symbol="100" user="100"/><hh:offset hangul="0" latin="0" hanja="0" japanese="0" other="0" symbol="0" user="0"/><hh:underline type="NONE" shape="SOLID" color="#000000"/><hh:strikeout shape="NONE" color="#000000"/><hh:outline type="NONE"/><hh:shadow type="NONE" color="#B2B2B2" offsetX="10" offsetY="10"/></hh:charPr>"##;

    /// #340 — 첫 charPr(합성의 복제 원본)가 굵게 · 기울임 · 파랑 · 밑줄 · 취소선 · 위첨자면, 그 값이 합성
    /// 결과로 새면 안 된다. 새면 합성본이 원본 id 0 과 같아져 중복 제거가 `charPrIDRef="0"` 을 준다.
    #[test]
    fn synthesis_does_not_inherit_base_flags() {
        let styled_base = BASE
            .replace(r##"textColor="#000000""##, r##"textColor="#0000FF""##)
            .replace(
                "<hh:underline type=\"NONE\"",
                "<hh:italic/><hh:bold/><hh:underline type=\"BOTTOM\"",
            )
            .replace(
                "<hh:strikeout shape=\"NONE\"",
                "<hh:strikeout shape=\"SOLID\"",
            )
            .replace("<hh:outline", "<hh:supscript/><hh:outline");
        let out = synthesize_char_pr(
            &styled_base,
            9,
            &CharShape {
                height: 1100,
                ..Default::default()
            },
            None,
        );
        assert!(!out.contains("<hh:italic/>"), "italic leaked: {out}");
        assert!(!out.contains("<hh:bold/>"), "bold leaked: {out}");
        assert!(!out.contains("<hh:supscript/>"), "supscript leaked: {out}");
        assert!(
            out.contains(r##"textColor="#000000""##),
            "color leaked: {out}"
        );
        assert!(
            out.contains("<hh:underline type=\"NONE\""),
            "underline leaked: {out}"
        );
        assert!(
            out.contains("<hh:strikeout shape=\"NONE\""),
            "strikeout leaked: {out}"
        );
        // 요청한 표지는 그대로
        let bold = synthesize_char_pr(
            &styled_base,
            9,
            &CharShape {
                bold: true,
                ..Default::default()
            },
            None,
        );
        assert_eq!(
            bold.matches("<hh:bold/>").count(),
            1,
            "exactly one bold: {bold}"
        );
        assert!(!bold.contains("<hh:italic/>"));
    }

    #[test]
    fn bold_synthesis_is_pure_bold_not_colored() {
        let shape = CharShape {
            bold: true,
            ..Default::default()
        };
        let out = synthesize_char_pr(BASE, 100, &shape, None);
        assert!(out.contains(r#"id="100""#), "new id assigned");
        assert!(out.contains("<hh:bold/>"), "bold marker present");
        assert!(
            out.contains(r##"textColor="#000000""##),
            "stays black (not the blue id=7 charPr)"
        );
        // bold must sit immediately before underline (schema order)
        assert!(
            out.contains("<hh:bold/><hh:underline"),
            "bold precedes underline"
        );
    }

    #[test]
    fn only_a_line_shape_is_a_strikeout() {
        let read = |shape: &str| {
            parse_char_pr(&format!(
                r##"<hh:charPr id="1" height="1000"><hh:strikeout shape="{shape}" color="#000000"/></hh:charPr>"##
            ))
            .strikeout
        };
        assert!(read("SOLID") && read("DOUBLE_SLIM"));
        // Hangul's placeholder for text that is not struck out, and a value nobody knows.
        assert!(!read("NONE") && !read("3D") && !read("LATER"));
    }

    #[test]
    fn superscript_synthesis_after_strikeout() {
        let shape = CharShape {
            superscript: true,
            ..Default::default()
        };
        let out = synthesize_char_pr(BASE, 50, &shape, None);
        assert!(
            out.contains("<hh:supscript/>"),
            "supscript marker present: {out}"
        );
        // Schema order: it must sit between strikeout and outline.
        let strike = out.find("<hh:strikeout").unwrap();
        let sup = out.find("<hh:supscript/>").unwrap();
        let outline = out.find("<hh:outline").unwrap();
        assert!(
            strike < sup && sup < outline,
            "supscript between strikeout and outline"
        );
        // Subscript is mutually exclusive (superscript wins).
        let both = synthesize_char_pr(
            BASE,
            51,
            &CharShape {
                superscript: true,
                subscript: true,
                ..Default::default()
            },
            None,
        );
        assert!(both.contains("<hh:supscript/>") && !both.contains("<hh:subscript/>"));
    }

    #[test]
    fn full_formatting_synthesis() {
        let shape = CharShape {
            height: 1400,
            bold: true,
            italic: true,
            underline: true,
            strikeout: true,
            text_color: Color::from_hex("#FF0000").unwrap(),
            ..Default::default()
        };
        let out = synthesize_char_pr(BASE, 7, &shape, None);
        assert!(out.contains(r#"height="1400""#));
        assert!(out.contains(r##"textColor="#FF0000""##));
        assert!(
            out.contains("<hh:italic/><hh:bold/><hh:underline"),
            "italic,bold (schema order) before underline"
        );
        assert!(out.contains(r#"<hh:underline type="BOTTOM""#));
        assert!(out.contains(r#"<hh:strikeout shape="SOLID""#));
    }

    #[test]
    fn patch_pool_inserts_and_bumps_itemcnt() {
        let header = r#"<hh:charProperties itemCnt="2"><hh:charPr id="0"/><hh:charPr id="1"/></hh:charProperties>"#;
        let out = patch_pool(header, "charProperties", "<hh:charPr id=\"2\"/>", 1);
        assert!(out.contains(r#"itemCnt="3""#), "itemCnt bumped 2→3");
        assert!(
            out.contains(r#"<hh:charPr id="2"/></hh:charProperties>"#),
            "fragment before close tag"
        );
    }

    #[test]
    fn parse_char_pr_recovers_formatting() {
        let shape = CharShape {
            bold: true,
            italic: true,
            underline: true,
            text_color: Color::from_hex("#C00000").unwrap(),
            ..Default::default()
        };
        let xml = synthesize_char_pr(BASE, 5, &shape, None);
        let back = parse_char_pr(&xml);
        assert!(back.bold && back.italic && back.underline);
        assert_eq!(back.text_color, Color::from_hex("#C00000").unwrap());
        assert_eq!(back.height, 1000, "height inherited from the base element");
        assert!(
            !parse_char_pr(BASE).bold,
            "the plain base parses as non-bold"
        );
    }

    #[test]
    fn parse_header_pools_reads_all_entries() {
        let header = format!(
            r#"<hh:charProperties itemCnt="2">{BASE}{}</hh:charProperties>"#,
            synthesize_char_pr(
                BASE,
                7,
                &CharShape {
                    bold: true,
                    text_color: Color::from_hex("#1F4E79").unwrap(),
                    ..Default::default()
                },
                None
            )
        );
        let pools = parse_header_pools(&header);
        assert_eq!(pools.char.len(), 2);
        let c7 = &pools.char[&7];
        assert!(c7.bold && c7.text_color == Color::from_hex("#1F4E79").unwrap());
        assert!(!pools.char[&0].bold);
    }

    #[test]
    fn max_pool_id_finds_highest() {
        let header = r#"<hh:charProperties itemCnt="3"><hh:charPr id="0"/><hh:charPr id="7"/><hh:charPr id="3"/></hh:charProperties>"#;
        assert_eq!(max_pool_id(header, "charProperties"), 7);
    }

    #[test]
    fn intern_font_reuses_existing_and_adds_new() {
        let header = r#"<hh:fontfaces itemCnt="2"><hh:fontface lang="HANGUL" fontCnt="2"><hh:font id="0" face="함초롬돋움" type="TTF" isEmbedded="0"><hh:typeInfo/></hh:font><hh:font id="1" face="함초롬바탕" type="TTF" isEmbedded="0"><hh:typeInfo/></hh:font></hh:fontface><hh:fontface lang="LATIN" fontCnt="1"><hh:font id="0" face="Times" type="TTF" isEmbedded="0"><hh:typeInfo/></hh:font></hh:fontface></hh:fontfaces>"#;
        // reuse existing face by name → id 1 in HANGUL, and a NEW id appended in LATIN
        let (out, fref) = intern_font(header, "함초롬바탕");
        assert!(fref.contains(r#"hangul="1""#), "reused HANGUL id 1: {fref}");
        assert!(
            out.contains(r#"<hh:fontface lang="HANGUL" fontCnt="2">"#),
            "HANGUL fontCnt unchanged (reused)"
        );
        // LATIN lacked the face → clone+append at id 1, fontCnt 1→2
        assert!(fref.contains(r#"latin="1""#), "LATIN got new id 1");
        assert!(
            out.contains(r#"<hh:fontface lang="LATIN" fontCnt="2">"#),
            "LATIN fontCnt bumped"
        );
        assert!(
            out.contains(r#"face="함초롬바탕"#),
            "new LATIN font has the requested face"
        );
    }

    #[test]
    fn default_char_pr_excludes_the_container_tag() {
        // The container <hh:charProperties> also starts with "<hh:charPr" — the extractor must
        // NOT grab it (doing so would clone a stray container open tag into every synthesized entry).
        let header = format!(r#"<hh:charProperties itemCnt="1">{BASE}</hh:charProperties>"#);
        let base = default_char_pr(&header).expect("found a charPr");
        assert!(
            base.starts_with("<hh:charPr "),
            "must be the individual element: {base}"
        );
        assert!(
            !base.contains("charProperties"),
            "must NOT include the container tag"
        );
        assert!(base.ends_with("</hh:charPr>"));
    }

    /// PIN TEST for the embedded `Skeleton.hwpx` (the base template the from-scratch HWPX synthesizer
    /// seeds and re-enters the synth pipeline through). EVERY invariant here is load-bearing: if the
    /// template is ever regenerated and one drifts, `build_synth_plan` silently no-ops
    /// (`header_out = None`) and ALL converted content renders as 바탕글 with NO error. This test
    /// fails LOUDLY instead. (Numbers measured directly from the file, not assumed.)
    #[test]
    fn skeleton_pin_invariants() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpx/Skeleton.hwpx"
        ))
        .expect("read corpus/hwpx/Skeleton.hwpx");
        let pkg = crate::package::Package::open(&bytes).expect("open Skeleton package");

        // header.xml — synth clones the DEFAULT charPr/paraPr (must be id=0) as the base for every
        // synthesized entry; appends new entries at max_pool_id+1 (so we pin the MAX id, not itemCnt).
        let header = String::from_utf8(pkg.read_header().expect("Skeleton has a header")).unwrap();
        let dc = default_char_pr(&header).expect("default charPr present");
        assert!(
            dc.starts_with(r#"<hh:charPr id="0""#),
            "default charPr must be id=0: {}",
            &dc[..40.min(dc.len())]
        );
        let dp = default_para_pr(&header).expect("default paraPr present");
        assert!(
            dp.starts_with(r#"<hh:paraPr id="0""#),
            "default paraPr must be id=0"
        );

        // Pool MAX ids (char/para are 0-based contiguous → max = itemCnt-1; borderFills are {1,2}).
        assert_eq!(
            max_pool_id(&header, "charProperties"),
            6,
            "charPr ids 0..=6 (itemCnt 7)"
        );
        assert_eq!(
            max_pool_id(&header, "paraProperties"),
            19,
            "paraPr ids 0..=19 (itemCnt 20)"
        );
        assert_eq!(
            max_pool_id(&header, "borderFills"),
            2,
            "borderFill ids {{1,2}}"
        );

        // itemCnt surface — patch_pool bumps these in lockstep; the Phase-4 validator asserts
        // itemCnt == childcount, so the starting values must be exact.
        assert!(
            header.contains(r#"<hh:charProperties itemCnt="7""#),
            "charProperties itemCnt=7"
        );
        assert!(
            header.contains(r#"<hh:paraProperties itemCnt="20""#),
            "paraProperties itemCnt=20"
        );
        assert!(
            header.contains(r#"<hh:fontfaces itemCnt="7""#),
            "fontfaces itemCnt=7"
        );
        assert!(
            header.contains(r#"<hh:borderFills itemCnt="2""#),
            "borderFills itemCnt=2"
        );

        // styles pool parses and carries the default 바탕글 (named-style application reads these).
        let styles = parse_styles(&header);
        assert!(
            styles.contains_key("바탕글"),
            "styles pool parses + has 바탕글: {} keys",
            styles.len()
        );

        // section0.xml — the body patch appends before </hs:sec>; the lone stub <hp:p> carries the
        // MANDATORY <hp:secPr> (page geometry). Deleting the stub would drop the secPr → damaged file.
        let sec0 =
            String::from_utf8(pkg.read_part("Contents/section0.xml").expect("section0")).unwrap();
        assert!(
            sec0.trim_end().ends_with("</hs:sec>"),
            "section0 ends with </hs:sec>"
        );
        assert!(
            sec0.contains("<hp:secPr"),
            "section0 stub carries the mandatory secPr"
        );
    }

    /// Batch C (#196): a shaded, all-solid-bordered borderFill parses into per-edge borders + the
    /// background shade; its NONE-direction slashes yield no diagonal.
    #[test]
    fn parse_border_fill_reads_edges_shade_no_diagonal() {
        let bf = r##"<hh:borderFill id="7" threeD="0" shadow="0"><hh:slash type="NONE" Crooked="0" isCounter="0"/><hh:backSlash type="NONE" Crooked="0" isCounter="0"/><hh:leftBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:rightBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:topBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:bottomBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:diagonal type="SOLID" width="0.1 mm" color="#000000"/><hc:fillBrush><hc:winBrush faceColor="#D8D8D8" hatchColor="#999999" alpha="0"/></hc:fillBrush></hh:borderFill>"##;
        let def = parse_border_fill(bf);
        assert!(def.borders.iter().all(Option::is_some), "all 4 edges set");
        assert!(def.has_border, "solid edges → visible border");
        assert_eq!(def.borders[0].unwrap().style, LineStyle::Solid);
        assert_eq!(def.shade, Some(Color::from_hex("#D8D8D8").unwrap()));
        assert!(
            def.diagonal.is_none(),
            "NONE-direction slashes → no diagonal"
        );
    }

    /// Batch C: a borderless white borderFill → all edges `Some(LineStyle::None)`, no shade, no border.
    #[test]
    fn parse_border_fill_borderless_none() {
        let bf = r##"<hh:borderFill id="1"><hh:slash type="NONE"/><hh:backSlash type="NONE"/><hh:leftBorder type="NONE" width="0.1 mm" color="#000000"/><hh:rightBorder type="NONE" width="0.1 mm" color="#000000"/><hh:topBorder type="NONE" width="0.1 mm" color="#000000"/><hh:bottomBorder type="NONE" width="0.1 mm" color="#000000"/><hh:diagonal type="NONE" width="0.1 mm" color="#000000"/><hc:fillBrush><hc:winBrush faceColor="none" hatchColor="#999999" alpha="0"/></hc:fillBrush></hh:borderFill>"##;
        let def = parse_border_fill(bf);
        assert!(def.borders.iter().all(Option::is_some));
        assert_eq!(def.borders[0].unwrap().style, LineStyle::None);
        assert!(!def.has_border, "all-NONE edges → no visible border");
        assert!(def.shade.is_none(), "faceColor none → no shade");
    }

    /// Batch C: a set slash direction + a real diagonal line → a `Slash` diagonal.
    #[test]
    fn parse_border_fill_diagonal_slash() {
        let bf = r##"<hh:borderFill id="9"><hh:slash type="SOLID" Crooked="0" isCounter="0"/><hh:backSlash type="NONE"/><hh:leftBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:rightBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:topBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:bottomBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:diagonal type="SOLID" width="0.1 mm" color="#FF0000"/></hh:borderFill>"##;
        let d = parse_border_fill(bf).diagonal.expect("diagonal present");
        assert_eq!(d.kind, DiagonalKind::Slash);
        assert_eq!(d.color, Color::from_hex("#FF0000").unwrap());
    }

    /// A diagonal written into a borderFill reads back the same, extra rays included — and a fill made from that one
    /// for a cell without a diagonal does not get it.
    #[test]
    fn a_diagonal_is_written_for_its_own_cell_only() {
        let edges = r##"<hh:leftBorder type="NONE" width="0.1 mm" color="#000000"/><hh:rightBorder type="NONE" width="0.1 mm" color="#000000"/><hh:topBorder type="NONE" width="0.1 mm" color="#000000"/><hh:bottomBorder type="NONE" width="0.1 mm" color="#000000"/>"##;
        let bare = format!(r##"<hh:borderFill id="1" threeD="0">{edges}</hh:borderFill>"##);
        let full = format!(
            r##"<hh:borderFill id="1" threeD="0"><hh:slash type="NONE" Crooked="0" isCounter="0"/><hh:backSlash type="NONE" Crooked="0" isCounter="0"/>{edges}<hh:diagonal type="SOLID" width="0.1 mm" color="#000000"/><hc:fillBrush><hc:winBrush faceColor="#D8D8D8" hatchColor="#999999" alpha="0"/></hc:fillBrush></hh:borderFill>"##
        );
        for base in [&bare, &full] {
            for (kind, rays) in [
                (DiagonalKind::Slash, [2, 0]),
                (DiagonalKind::BackSlash, [0, 2]),
                (DiagonalKind::BackSlash, [0, 3]),
                (DiagonalKind::Cross, [7, 6]),
            ] {
                let want = CellDiagonal {
                    kind,
                    rays,
                    color: Color::from_hex("#41C7F4").unwrap(),
                    width_px: 2.3,
                };
                let made =
                    synthesize_border_fill_full(base, 9, &[None; 4], Some(&want), None, None);
                assert_eq!(parse_border_fill(&made).diagonal, Some(want), "{made}");
                let order: Vec<usize> = [
                    "<hh:slash",
                    "<hh:backSlash",
                    "<hh:leftBorder",
                    "<hh:diagonal",
                ]
                .iter()
                .filter_map(|t| made.find(t))
                .collect();
                assert!(order.is_sorted(), "OWPML child order: {made}");

                let other = synthesize_border_fill_full(&made, 10, &[None; 4], None, None, None);
                assert_eq!(parse_border_fill(&other).diagonal, None, "{other}");
            }
        }
        let same = synthesize_border_fill_full(&full, 1, &[None; 4], None, None, None);
        assert_eq!(same, full, "a fill without a diagonal is left as it was");
    }

    /// Batch D (#196): a charPr's `<hh:fontRef hangul>` resolves to the Hangul fontface's face name,
    /// so `CharShape::font_family` carries the real family (serif 명조 vs gothic).
    #[test]
    fn parse_header_pools_resolves_font_family() {
        let header = concat!(
            r#"<hh:fontfaces itemCnt="7"><hh:fontface lang="HANGUL" fontCnt="2">"#,
            r#"<hh:font id="0" face="맑은 고딕" type="TTF" isEmbedded="0"><hh:typeInfo/></hh:font>"#,
            r#"<hh:font id="1" face="한컴바탕" type="TTF" isEmbedded="0"><hh:typeInfo/></hh:font>"#,
            r#"</hh:fontface></hh:fontfaces>"#,
            r#"<hh:charProperties itemCnt="2">"#,
            r##"<hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:fontRef hangul="0" latin="0" hanja="0" japanese="0" other="0" symbol="0" user="0"/></hh:charPr>"##,
            r##"<hh:charPr id="1" height="1000" textColor="#000000" shadeColor="none"><hh:fontRef hangul="1" latin="0" hanja="0" japanese="0" other="0" symbol="0" user="0"/></hh:charPr>"##,
            r#"</hh:charProperties>"#,
        );
        let pools = parse_header_pools(header);
        assert_eq!(pools.char[&0].font_family.as_deref(), Some("맑은 고딕"));
        assert_eq!(pools.char[&1].font_family.as_deref(), Some("한컴바탕"));
    }

    /// Batch C: the borderFill pool parses off a real header (dedup/id-keyed).
    #[test]
    fn parse_header_pools_reads_border_pool() {
        let header = concat!(
            r#"<hh:borderFills itemCnt="2">"#,
            r##"<hh:borderFill id="1"><hh:slash type="NONE"/><hh:backSlash type="NONE"/><hh:leftBorder type="NONE" width="0.1 mm" color="#000000"/><hh:rightBorder type="NONE" width="0.1 mm" color="#000000"/><hh:topBorder type="NONE" width="0.1 mm" color="#000000"/><hh:bottomBorder type="NONE" width="0.1 mm" color="#000000"/><hh:diagonal type="NONE" width="0.1 mm" color="#000000"/></hh:borderFill>"##,
            r##"<hh:borderFill id="2"><hh:slash type="NONE"/><hh:backSlash type="NONE"/><hh:leftBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:rightBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:topBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:bottomBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:diagonal type="NONE" width="0.1 mm" color="#000000"/><hc:fillBrush><hc:winBrush faceColor="#F2F2F2" hatchColor="#999999" alpha="0"/></hc:fillBrush></hh:borderFill>"##,
            r#"</hh:borderFills>"#,
        );
        let pools = parse_header_pools(header);
        assert_eq!(pools.border.len(), 2);
        assert!(!pools.border[&1].has_border);
        assert!(pools.border[&2].has_border);
        assert_eq!(
            pools.border[&2].shade,
            Some(Color::from_hex("#F2F2F2").unwrap())
        );
    }

    /// Batch C fix: a Hancom-native shaded cell encodes TWO `<hc:fillBrush>` — the first
    /// `faceColor="none"`, the second the real color. `parse_fill_shade` must take the LAST winBrush
    /// (rhwp last-wins), else the "none" wins and the cell renders white (was: 133 gray cells dropped).
    #[test]
    fn parse_fill_shade_takes_last_winbrush_of_double_fillbrush() {
        let header = concat!(
            r#"<hh:borderFills itemCnt="1">"#,
            r##"<hh:borderFill id="1"><hh:slash type="NONE"/><hh:backSlash type="NONE"/><hh:leftBorder type="NONE" width="0.1 mm" color="#000000"/><hh:rightBorder type="NONE" width="0.1 mm" color="#000000"/><hh:topBorder type="NONE" width="0.1 mm" color="#000000"/><hh:bottomBorder type="NONE" width="0.1 mm" color="#000000"/><hh:diagonal type="NONE" width="0.1 mm" color="#000000"/><hc:fillBrush><hc:winBrush faceColor="none" hatchColor="#000000" alpha="0"/></hc:fillBrush><hc:fillBrush><hc:winBrush faceColor="#D6D6D6" hatchColor="#000000" alpha="0"/></hc:fillBrush></hh:borderFill>"##,
            r#"</hh:borderFills>"#,
        );
        let pools = parse_header_pools(header);
        assert_eq!(
            pools.border[&1].shade,
            Some(Color::from_hex("#D6D6D6").unwrap())
        );
    }

    /// #557 — 머리말의 `PERCENT value="0"` 은 「값 없음」이 아니라 0% 다(표지를 켠다). 다른 값 · 다른 종류의
    /// 0 은 켜지 않는다.
    #[test]
    fn an_explicit_zero_percent_line_spacing_is_marked() {
        let pr = |ty: &str, v: i32| {
            parse_para_pr(&format!(
                r#"<hh:paraPr id="0"><hh:lineSpacing type="{ty}" value="{v}" unit="HWPUNIT"/></hh:paraPr>"#
            ))
        };
        let zero = pr("PERCENT", 0);
        assert!(zero.zero_line_spacing);
        assert_eq!(
            (zero.line_spacing_type, zero.line_spacing_value),
            (LineSpacingType::Percent, 0)
        );
        assert!(!pr("PERCENT", 160).zero_line_spacing);
        assert!(!pr("FIXED", 0).zero_line_spacing);
        assert!(
            !parse_para_pr(r#"<hh:paraPr id="0"/>"#).zero_line_spacing,
            "줄 간격이 없으면 표지도 없다"
        );
    }

    /// #541: the converted secPr carries the section's 「빈 줄 감추기」 — the skeleton's is always "0".
    #[test]
    fn patch_page_writes_hide_first_empty_line() {
        let xml = r#"<hp:secPr><hp:visibility hideFirstHeader="0" hideFirstEmptyLine="0" showLineNumber="0"/><hp:pagePr landscape="WIDELY" width="1" height="1"><hp:margin left="0" right="0" top="0" bottom="0" header="0" footer="0" gutter="0"/></hp:pagePr></hp:secPr>"#;
        let on = PageSetup {
            hide_first_empty_line: true,
            ..PageSetup::default()
        };
        assert!(patch_page(xml, &on).contains(r#"hideFirstEmptyLine="1""#));
        assert!(patch_page(xml, &PageSetup::default()).contains(r#"hideFirstEmptyLine="0""#));
        assert!(
            patch_page(xml, &on).contains(r#"hideFirstHeader="0""#),
            "the other flags stay"
        );
    }

    /// #647 — `hp:case`(HwpUnitChar) 밖의 여백 · 고정 줄 간격은 2배 단위라 반으로 읽는다.
    #[test]
    fn parse_para_pr_halves_legacy_margins_outside_the_hwpunitchar_case() {
        // #647 — hp:case(HwpUnitChar) 값은 실값, hp:switch 없는 여백 · 고정 줄 간격은 HWP5 이진과 같은 2배 단위다.
        let plain = r#"<hh:paraPr id="1"><hh:margin><hc:intent value="-3036" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="458" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="600" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="FIXED" value="3120" unit="HWPUNIT"/></hh:paraPr>"#;
        let ps = parse_para_pr(plain);
        assert_eq!(
            (ps.indent, ps.right_margin, ps.space_after),
            (-1518, 229, 300)
        );
        assert_eq!(ps.line_spacing_value, 1560);
        let switch = r#"<hh:paraPr id="2"><hp:switch><hp:case hp:required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar"><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="600" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="FIXED" value="1560" unit="HWPUNIT"/></hp:case><hp:default><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="1200" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="FIXED" value="3120" unit="HWPUNIT"/></hp:default></hp:switch></hh:paraPr>"#;
        let ps = parse_para_pr(switch);
        assert_eq!((ps.space_after, ps.line_spacing_value), (600, 1560));
        // 비율은 두 갈래가 같다 — 반으로 나누지 않는다.
        let pct = r#"<hh:paraPr id="3"><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr>"#;
        assert_eq!(parse_para_pr(pct).line_spacing_value, 160);

        // HwpUnitChar 가 아닌 case 는 레거시 쪽(2배) — 반으로 읽는다.
        let other_case = r#"<hh:paraPr id="3"><hp:switch><hp:case hp:required-namespace="http://example.com/other"><hh:margin><hc:next value="600" unit="HWPUNIT"/></hh:margin></hp:case></hp:switch></hh:paraPr>"#;
        assert_eq!(parse_para_pr(other_case).space_after, 300);
        // 새 문단 모양의 바탕이 switch 없는 고정 줄 간격(2V)이면 실값 V 로 읽는다(그래야 case 에 V · default 에 2V).
        assert_eq!(
            base_line_spacing(
                r#"<hh:paraPr id="0"><hh:lineSpacing type="FIXED" value="3120" unit="HWPUNIT"/></hh:paraPr>"#
            ),
            ("FIXED".to_string(), 1560)
        );
        assert_eq!(
            base_line_spacing(
                r#"<hh:paraPr id="0"><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr>"#
            ),
            ("PERCENT".to_string(), 160)
        );
    }

    /// 문단 모양의 쪽 나눔 표시 넷은 저마다 제 속성으로 쓰고 다시 읽는다 — `breakSetting` 이 있는 바탕에도 없는 바탕에도.
    #[test]
    fn page_flags_of_a_paragraph_shape_survive_the_header() {
        let without =
            r#"<hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/></hh:paraPr>"#;
        let with = r#"<hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="BREAK_WORD" widowOrphan="1" keepWithNext="1" keepLines="1" pageBreakBefore="1" lineWrap="BREAK"/></hh:paraPr>"#;
        for base in [without, with] {
            for bits in 0u8..16 {
                let on = |bit: u8| (bits >> bit) & 1 == 1;
                let shape = ParaShape {
                    widow_orphan: on(0),
                    keep_with_next: on(1),
                    keep_lines: on(2),
                    page_break_before: on(3),
                    ..Default::default()
                };
                let back = parse_para_pr(&synthesize_para_pr(base, 7, &shape));
                assert_eq!(
                    [
                        back.widow_orphan,
                        back.keep_with_next,
                        back.keep_lines,
                        back.page_break_before
                    ],
                    [on(0), on(1), on(2), on(3)],
                    "{base}"
                );
            }
        }
    }

    /// #610: `<hh:breakSetting>` 의 라틴 3종 · 한글 2종(한컴 OWPML 역전: BREAK_WORD=어절, KEEP_WORD=글자)과
    /// 속성 없음 · 모르는 값의 기본값(KeepWord)을 읽는다.
    #[test]
    fn parse_para_pr_reads_break_setting_values_and_defaults() {
        let cases = [
            (
                "KEEP_WORD",
                "BREAK_WORD",
                LineBreakLatin::KeepWord,
                LineBreakNonLatin::KeepWord,
            ),
            (
                "HYPHENATION",
                "BREAK_WORD",
                LineBreakLatin::Hyphenation,
                LineBreakNonLatin::KeepWord,
            ),
            (
                "BREAK_WORD",
                "BREAK_WORD",
                LineBreakLatin::BreakWord,
                LineBreakNonLatin::KeepWord,
            ),
            (
                "KEEP_WORD",
                "KEEP_WORD",
                LineBreakLatin::KeepWord,
                LineBreakNonLatin::BreakWord,
            ),
            (
                "HYPHENATION",
                "KEEP_WORD",
                LineBreakLatin::Hyphenation,
                LineBreakNonLatin::BreakWord,
            ),
            (
                "BREAK_WORD",
                "KEEP_WORD",
                LineBreakLatin::BreakWord,
                LineBreakNonLatin::BreakWord,
            ),
            (
                "UNKNOWN_VAL",
                "UNKNOWN_VAL",
                LineBreakLatin::KeepWord,
                LineBreakNonLatin::KeepWord,
            ),
        ];
        for (lat_s, non_s, exp_lat, exp_non) in cases {
            let xml = format!(
                r#"<hh:paraPr id="0"><hh:breakSetting breakLatinWord="{lat_s}" breakNonLatinWord="{non_s}" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/></hh:paraPr>"#
            );
            let ps = parse_para_pr(&xml);
            assert_eq!(ps.break_latin, exp_lat, "latin={lat_s}");
            assert_eq!(ps.break_non_latin, exp_non, "non_latin={non_s}");
        }

        // 속성 없음 · breakSetting 없음 → 기본값 KeepWord.
        let absent =
            parse_para_pr(r#"<hh:paraPr id="0"><hh:align horizontal="LEFT"/></hh:paraPr>"#);
        assert_eq!(absent.break_latin, LineBreakLatin::KeepWord);
        assert_eq!(absent.break_non_latin, LineBreakNonLatin::KeepWord);

        let partial = parse_para_pr(
            r#"<hh:paraPr id="0"><hh:breakSetting widowOrphan="0" pageBreakBefore="1"/></hh:paraPr>"#,
        );
        assert_eq!(partial.break_latin, LineBreakLatin::KeepWord);
        assert_eq!(partial.break_non_latin, LineBreakNonLatin::KeepWord);
        assert!(partial.page_break_before);
    }

    /// #610: `synthesize_para_pr` 가 `ParaShape` 의 줄 나눔 기준을 방출해 왕복 보존한다
    /// (기본 paraPr 에 breakSetting 이 있든 없든, base 의 값이 새지 않는다).
    #[test]
    fn synthesize_para_pr_round_trips_break_settings() {
        let base_with_bs = r#"<hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hh:heading type="NONE" idRef="0" level="0"/><hh:breakSetting breakLatinWord="BREAK_WORD" breakNonLatinWord="KEEP_WORD" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hp:switch><hp:case hp:required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar"><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hp:case><hp:default><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hp:default></hp:switch></hh:paraPr>"#;
        let base_no_bs = r#"<hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hp:switch><hp:case hp:required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar"><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hp:case><hp:default><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hp:default></hp:switch></hh:paraPr>"#;

        let combos = [
            (LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord),
            (LineBreakLatin::KeepWord, LineBreakNonLatin::BreakWord),
            (LineBreakLatin::Hyphenation, LineBreakNonLatin::KeepWord),
            (LineBreakLatin::BreakWord, LineBreakNonLatin::BreakWord),
            (LineBreakLatin::BreakWord, LineBreakNonLatin::KeepWord),
        ];
        for base in [base_with_bs, base_no_bs] {
            for (lat, non) in combos {
                let shape = ParaShape {
                    break_latin: lat,
                    break_non_latin: non,
                    ..Default::default()
                };
                let xml = synthesize_para_pr(base, 42, &shape);
                let back = parse_para_pr(&xml);
                assert_eq!(back.break_latin, lat, "roundtrip latin failed: {xml}");
                assert_eq!(
                    back.break_non_latin, non,
                    "roundtrip non_latin failed: {xml}"
                );
            }
        }

        // derive_para_pr 가 breakSetting 없는 paraPr 에 삽입할 때도 기본값(KeepWord)을 보존한다.
        let derived = derive_para_pr(
            base_no_bs,
            43,
            &ParaShapePatch {
                keep_with_next: Some(true),
                ..Default::default()
            },
        );
        let back = parse_para_pr(&derived);
        assert_eq!(back.break_latin, LineBreakLatin::KeepWord);
        assert_eq!(back.break_non_latin, LineBreakNonLatin::KeepWord);
    }
}
