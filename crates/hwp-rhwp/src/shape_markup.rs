//! A drawing object of a binary `.hwp` as the OWPML element it becomes when the document is written as HWPX.
//!
//! The model keeps what layout and painting need ([`ShapeRef`]). An HWPX document writes its shapes back from its
//! own XML; a `.hwp` has none, so the element is made here, where every attribute of the record is at hand
//! ([`ShapeMarkup`]). Element order: Hangul's own files.

use std::fmt::Write;

use hwp_model::prelude::*;
use rhwp::model::shape::{
    CommonObjAttr, DrawingObjAttr, HorzAlign, HorzRelTo, ShapeComponentAttr, ShapeObject,
    TextBox as RTextBox, TextFlow, TextWrap, VertAlign, VertRelTo,
};
use rhwp::model::style::{Fill, FillType, ImageFill};
use rhwp::model::table::VerticalAlign;

/// Lift `shape` with its text box and members. `body` lifts the paragraphs of a text box and `picture` registers a
/// group member's picture. `None` = a kind this writer has no element for (a curve, an arc, a connector, an OLE
/// object), also as the member of a group: a group is kept whole or not at all.
pub(crate) fn lift_shape(
    shape: &ShapeObject,
    member: bool,
    body: &dyn Fn(&[rhwp::model::paragraph::Paragraph]) -> Vec<Block>,
    picture: &dyn Fn(u16) -> Option<String>,
) -> Option<ShapeRef> {
    let mut head = String::new();
    let mut tail = String::new();
    let mut images = Vec::new();
    let mut children = Vec::new();
    let mut text_box = None;
    let (kind, tag, common, attr, drawing) = match shape {
        ShapeObject::Rectangle(s) => {
            open(
                &mut head,
                "rect",
                &s.common,
                &s.drawing.shape_attr,
                instance(&s.drawing),
                member,
            );
            let _ = write!(head, " ratio=\"{}\">", s.round_rate);
            for i in 0..4 {
                let _ = write!(
                    tail,
                    "<hc:pt{i} x=\"{}\" y=\"{}\"/>",
                    s.x_coords[i], s.y_coords[i]
                );
            }
            (
                ShapeKind::Rect,
                "rect",
                &s.common,
                &s.drawing.shape_attr,
                Some(&s.drawing),
            )
        }
        ShapeObject::Line(s) if s.connector.is_none() => {
            open(
                &mut head,
                "line",
                &s.common,
                &s.drawing.shape_attr,
                instance(&s.drawing),
                member,
            );
            let _ = write!(
                head,
                " isReverseHV=\"{}\">",
                u8::from(s.started_right_or_bottom)
            );
            let _ = write!(
                tail,
                "<hc:startPt x=\"{}\" y=\"{}\"/><hc:endPt x=\"{}\" y=\"{}\"/>",
                s.start.x, s.start.y, s.end.x, s.end.y
            );
            (
                other("line"),
                "line",
                &s.common,
                &s.drawing.shape_attr,
                Some(&s.drawing),
            )
        }
        ShapeObject::Ellipse(s) => {
            open(
                &mut head,
                "ellipse",
                &s.common,
                &s.drawing.shape_attr,
                instance(&s.drawing),
                member,
            );
            let arc = match (s.attr >> 2) & 0xFF {
                1 => "PIE",
                2 => "CHORD",
                _ => "NORMAL",
            };
            let _ = write!(
                head,
                " intervalDirty=\"{}\" hasArcPr=\"{}\" arcType=\"{arc}\">",
                s.attr & 1,
                (s.attr >> 1) & 1
            );
            for (name, p) in [
                ("center", s.center),
                ("ax1", s.axis1),
                ("ax2", s.axis2),
                ("start1", s.start1),
                ("end1", s.end1),
                ("start2", s.start2),
                ("end2", s.end2),
            ] {
                let _ = write!(tail, "<hc:{name} x=\"{}\" y=\"{}\"/>", p.x, p.y);
            }
            (
                other("ellipse"),
                "ellipse",
                &s.common,
                &s.drawing.shape_attr,
                Some(&s.drawing),
            )
        }
        ShapeObject::Polygon(s) => {
            open(
                &mut head,
                "polygon",
                &s.common,
                &s.drawing.shape_attr,
                instance(&s.drawing),
                member,
            );
            head.push('>');
            for p in &s.points {
                let _ = write!(tail, "<hc:pt x=\"{}\" y=\"{}\"/>", p.x, p.y);
            }
            (
                other("polygon"),
                "polygon",
                &s.common,
                &s.drawing.shape_attr,
                Some(&s.drawing),
            )
        }
        ShapeObject::Group(s) => {
            open(
                &mut head,
                "container",
                &s.common,
                &s.shape_attr,
                s.common.instance_id,
                member,
            );
            head.push('>');
            children = s
                .children
                .iter()
                .map(|c| lift_shape(c, true, body, picture))
                .collect::<Option<Vec<_>>>()?;
            (
                ShapeKind::Container,
                "container",
                &s.common,
                &s.shape_attr,
                None,
            )
        }
        // A picture outside a group is an `ImageRef` of its paragraph.
        ShapeObject::Picture(s) if member => {
            let bin_ref = picture(s.image_attr.bin_data_id)?;
            open(
                &mut head,
                "pic",
                &s.common,
                &s.shape_attr,
                s.instance_id,
                member,
            );
            head.push_str(" reverse=\"0\">");
            let _ = write!(
                tail,
                "<hc:img binaryItemIDRef=\"{bin_ref}\" bright=\"{}\" contrast=\"{}\" effect=\"REAL_PIC\" alpha=\"0\"/><hp:imgRect>",
                s.image_attr.brightness, s.image_attr.contrast
            );
            for i in 0..4 {
                let _ = write!(
                    tail,
                    "<hc:pt{i} x=\"{}\" y=\"{}\"/>",
                    s.border_x[i], s.border_y[i]
                );
            }
            let _ = write!(
                tail,
                "</hp:imgRect><hp:imgClip left=\"{}\" right=\"{}\" top=\"{}\" bottom=\"{}\"/><hp:inMargin left=\"{}\" right=\"{}\" top=\"{}\" bottom=\"{}\"/><hp:imgDim dimwidth=\"{}\" dimheight=\"{}\"/><hp:effects/>",
                s.crop.left, s.crop.right, s.crop.top, s.crop.bottom,
                s.padding.left, s.padding.right, s.padding.top, s.padding.bottom,
                s.crop.right, s.crop.bottom,
            );
            images.push(bin_ref);
            (other("pic"), "pic", &s.common, &s.shape_attr, None)
        }
        _ => return None,
    };
    component(&mut head, attr);
    let mut out = ShapeRef {
        kind,
        group_box: member.then(|| member_box(attr)).flatten(),
        children,
        ..Default::default()
    };
    if let Some(d) = drawing {
        line_shape(&mut head, d);
        fill_brush(&mut head, &d.fill);
        shadow(&mut head, d);
        out.line_color = (d.border_line.color != u32::MAX).then(|| color(d.border_line.color));
        out.line_width = d.border_line.width;
        out.line_style = match d.border_line.attr & 0x3F {
            0 => LineStyle::None,
            2 | 7 => LineStyle::Dotted,
            3..=6 => LineStyle::Dashed,
            8..=11 => LineStyle::Double,
            _ => LineStyle::Solid,
        };
        out.fill = (d.fill.fill_type == FillType::Solid)
            .then(|| d.fill.solid.as_ref().map(|s| color(s.background_color)))
            .flatten();
        if let Some(tb) = d.text_box.as_ref().filter(|tb| !tb.paragraphs.is_empty()) {
            tail = open_text_box(&mut head, tb) + &tail;
            text_box = Some(TextBox {
                margin: [
                    tb.margin_left,
                    tb.margin_right,
                    tb.margin_top,
                    tb.margin_bottom,
                ]
                .map(i32::from),
                vert_align: list_align(tb.vertical_align).to_string(),
                body: body(&tb.paragraphs),
            });
        }
    }
    out.text_box = text_box;
    if member {
        out.width = attr.current_width as i32;
        out.height = attr.current_height as i32;
    } else {
        placement(&mut tail, common);
        out.width = common.width as i32;
        out.height = common.height as i32;
        out.treat_as_char = common.treat_as_char;
        out.vert_rel_to = vert_rel(common.vert_rel_to).to_string();
        out.horz_rel_to = horz_rel(common.horz_rel_to).to_string();
        out.vert_align = vert_align(common.vert_align).to_string();
        out.horz_align = horz_align(common.horz_align).to_string();
        out.vert_offset = common.vertical_offset as i32;
        out.horz_offset = common.horizontal_offset as i32;
        out.out_margin = [
            common.margin.left,
            common.margin.right,
            common.margin.top,
            common.margin.bottom,
        ]
        .map(i32::from);
    }
    out.text_wrap = text_wrap(common.text_wrap).to_string();
    let _ = write!(tail, "</hp:{tag}>");
    out.markup = Some(Box::new(ShapeMarkup { head, tail, images }));
    Some(out)
}

fn other(tag: &str) -> ShapeKind {
    ShapeKind::Other(tag.to_string())
}

fn instance(d: &DrawingObjAttr) -> u32 {
    d.inst_id
}

/// The open tag up to the attributes only this kind has.
fn open(
    out: &mut String,
    tag: &str,
    c: &CommonObjAttr,
    a: &ShapeComponentAttr,
    instance: u32,
    member: bool,
) {
    let numbering = match (c.attr >> 26) & 7 {
        _ if member => "NONE",
        1 => "PICTURE",
        2 => "TABLE",
        3 => "EQUATION",
        _ => "NONE",
    };
    let wrap = if member {
        "TOP_AND_BOTTOM"
    } else {
        text_wrap(c.text_wrap)
    };
    let flow = match c.text_flow {
        TextFlow::BothSides => "BOTH_SIDES",
        TextFlow::LeftOnly => "LEFT_ONLY",
        TextFlow::RightOnly => "RIGHT_ONLY",
        TextFlow::LargestOnly => "LARGEST_ONLY",
    };
    let _ = write!(
        out,
        "<hp:{tag} id=\"{}\" zOrder=\"{}\" numberingType=\"{numbering}\" textWrap=\"{}\" textFlow=\"{flow}\" lock=\"0\" dropcapstyle=\"None\" href=\"\" groupLevel=\"{}\" instid=\"{}\"",
        c.instance_id,
        c.z_order,
        wrap,
        a.group_level,
        if instance != 0 { instance } else { c.instance_id },
    );
}

/// `offset` … `renderingInfo`: where the shape stands in its group, its sizes, and its transforms.
fn component(out: &mut String, a: &ShapeComponentAttr) {
    let _ = write!(
        out,
        "<hp:offset x=\"{}\" y=\"{}\"/><hp:orgSz width=\"{}\" height=\"{}\"/><hp:curSz width=\"{}\" height=\"{}\"/><hp:flip horizontal=\"{}\" vertical=\"{}\"/><hp:rotationInfo angle=\"{}\" centerX=\"{}\" centerY=\"{}\" rotateimage=\"{}\"/><hp:renderingInfo>",
        // Hangul writes a negative offset unsigned.
        a.offset_x as u32,
        a.offset_y as u32,
        a.original_width,
        a.original_height,
        a.current_width,
        a.current_height,
        u8::from(a.horz_flip),
        u8::from(a.vert_flip),
        a.rotation_angle,
        a.rotation_center.x,
        a.rotation_center.y,
        (a.flip >> 19) & 1,
    );
    let (translate, pairs) = matrices(a);
    matrix(out, "transMatrix", &translate);
    for (scale, rotate) in &pairs {
        matrix(out, "scaMatrix", scale);
        matrix(out, "rotMatrix", rotate);
    }
    out.push_str("</hp:renderingInfo>");
}

type Matrix = [f64; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// The record's transforms: a count, the translation, then a scale and a rotation for each level (the outermost
/// first). A record without them only moves to its offset.
fn matrices(a: &ShapeComponentAttr) -> (Matrix, Vec<(Matrix, Matrix)>) {
    let raw = &a.raw_rendering;
    let read = |at: usize| -> Option<Matrix> {
        let mut m = IDENTITY;
        for (i, v) in m.iter_mut().enumerate() {
            let bytes = raw.get(at + i * 8..at + i * 8 + 8)?;
            *v = f64::from_le_bytes(bytes.try_into().ok()?);
        }
        m.iter().all(|v| v.is_finite()).then_some(m)
    };
    let all = || {
        let count = usize::from(u16::from_le_bytes([*raw.first()?, *raw.get(1)?]));
        let pairs = (0..count)
            .map(|k| Some((read(50 + k * 96)?, read(98 + k * 96)?)))
            .collect::<Option<Vec<_>>>()?;
        Some((read(2)?, pairs))
    };
    let moved = [1.0, 0.0, a.offset_x.into(), 0.0, 1.0, a.offset_y.into()];
    all().unwrap_or((moved, vec![(IDENTITY, IDENTITY)]))
}

/// [`group_member_box`] of a record.
fn member_box(a: &ShapeComponentAttr) -> Option<[HwpUnit; 4]> {
    let (translate, pairs) = matrices(a);
    let mut all = vec![translate];
    all.extend(
        pairs
            .into_iter()
            .flat_map(|(scale, rotate)| [scale, rotate]),
    );
    group_member_box(&all, (a.original_width as i32, a.original_height as i32))
}

fn matrix(out: &mut String, name: &str, m: &Matrix) {
    let _ = write!(out, "<hc:{name}");
    for (i, v) in m.iter().enumerate() {
        // Hangul writes at most six decimals. Adding 0 turns -0 into 0.
        let v = (v * 1e6).round() / 1e6 + 0.0;
        let _ = write!(out, " e{}=\"{v}\"", i + 1);
    }
    out.push_str("/>");
}

fn line_shape(out: &mut String, d: &DrawingObjAttr) {
    let line = &d.border_line;
    let style = match line.attr & 0x3F {
        0 => "NONE",
        2 => "DOT",
        3 => "DASH",
        4 => "DASH_DOT",
        5 => "DASH_DOT_DOT",
        6 => "LONG_DASH",
        7 => "CIRCLE",
        8 => "DOUBLE_SLIM",
        9 => "SLIM_THICK",
        10 => "THICK_SLIM",
        11 => "SLIM_THICK_SLIM",
        _ => "SOLID",
    };
    let cap = match (line.attr >> 6) & 0x0F {
        1 => "FLAT",
        2 => "SQUARE",
        _ => "ROUND",
    };
    let arrow = |v: u32| {
        const SIZES: [&str; 9] = [
            "SMALL_SMALL",
            "SMALL_MEDIUM",
            "SMALL_BIG",
            "MEDIUM_SMALL",
            "MEDIUM_MEDIUM",
            "MEDIUM_BIG",
            "BIG_SMALL",
            "BIG_MEDIUM",
            "BIG_BIG",
        ];
        SIZES.get((v & 0x0F) as usize).copied().unwrap_or(SIZES[0])
    };
    // 1 → ARROW in Hangul's own .hwp and .hwpx of one document; the others in the format's order, the last three
    // hollow or filled.
    let (head_fill, tail_fill) = ((line.attr >> 30) & 1, line.attr >> 31);
    let ending = |v: u32, filled: u32| match (v & 0x3F, filled) {
        (1, _) => "ARROW",
        (2, _) => "SPEAR",
        (3, _) => "CONCAVE_ARROW",
        (4, 0) => "EMPTY_DIAMOND",
        (4, _) => "FILLED_DIAMOND",
        (5, 0) => "EMPTY_CIRCLE",
        (5, _) => "FILLED_CIRCLE",
        (6, 0) => "EMPTY_BOX",
        (6, _) => "FILLED_BOX",
        _ => "NORMAL",
    };
    let (head, tail) = (
        ending(line.attr >> 10, head_fill),
        ending(line.attr >> 16, tail_fill),
    );
    let outline = match line.outline_style {
        1 => "OUTER",
        2 => "INNER",
        _ => "NORMAL",
    };
    let _ = write!(
        out,
        "<hp:lineShape color=\"{}\" width=\"{}\" style=\"{style}\" endCap=\"{cap}\" headStyle=\"{head}\" tailStyle=\"{tail}\" headfill=\"{head_fill}\" tailfill=\"{tail_fill}\" headSz=\"{}\" tailSz=\"{}\" outlineStyle=\"{outline}\" alpha=\"0\"/>",
        line_color(line.color),
        line.width,
        arrow(line.attr >> 22),
        arrow(line.attr >> 26),
    );
}

/// `<hc:fillBrush>`. A picture fill is written as its colour-less brush: the model does not carry its picture.
fn fill_brush(out: &mut String, fill: &Fill) {
    let alpha = f64::from(fill.alpha) / 255.0;
    match (fill.fill_type, &fill.solid, &fill.gradient) {
        (FillType::Solid, Some(s), _) | (FillType::None, Some(s), _) => {
            let face = if s.background_color == u32::MAX {
                "none".to_string()
            } else {
                color(s.background_color).to_hex()
            };
            let hatch = match s.pattern_type {
                1 => " hatchStyle=\"HORIZONTAL\"",
                2 => " hatchStyle=\"VERTICAL\"",
                3 => " hatchStyle=\"BACK_SLASH\"",
                4 => " hatchStyle=\"SLASH\"",
                5 => " hatchStyle=\"CROSS\"",
                6 => " hatchStyle=\"CROSS_DIAGONAL\"",
                _ => "",
            };
            let _ = write!(
                out,
                "<hc:fillBrush><hc:winBrush faceColor=\"{face}\" hatchColor=\"{}\"{hatch} alpha=\"{alpha}\"/></hc:fillBrush>",
                color(s.pattern_color).to_hex()
            );
        }
        (FillType::Gradient, _, Some(g)) => {
            let kind = match g.gradient_type {
                2 => "RADIAL",
                3 => "CONICAL",
                4 => "SQUARE",
                _ => "LINEAR",
            };
            let _ = write!(
                out,
                "<hc:fillBrush><hc:gradation type=\"{kind}\" angle=\"{}\" centerX=\"{}\" centerY=\"{}\" step=\"{}\" colorNum=\"{}\" stepCenter=\"{}\" alpha=\"{alpha}\">",
                g.angle, g.center_x, g.center_y, g.blur, g.colors.len(), g.step_center
            );
            for c in &g.colors {
                let _ = write!(out, "<hc:color value=\"{}\"/>", color(*c).to_hex());
            }
            out.push_str("</hc:gradation></hc:fillBrush>");
        }
        _ => {}
    }
}

/// The `<hc:imgBrush>` of a cell filled with a picture.
pub(crate) fn image_brush(fill: &ImageFill, bin_ref: &str) -> String {
    use rhwp::model::style::ImageFillMode as M;
    let mode = match fill.fill_mode {
        M::TileAll => "TILE",
        M::TileHorzTop => "TILE_HORZ_TOP",
        M::TileHorzBottom => "TILE_HORZ_BOTTOM",
        M::TileVertLeft => "TILE_VERT_LEFT",
        M::TileVertRight => "TILE_VERT_RIGHT",
        M::FitToSize | M::Total => "TOTAL",
        M::Center => "CENTER",
        M::CenterTop => "CENTER_TOP",
        M::CenterBottom => "CENTER_BOTTOM",
        M::LeftCenter => "LEFT_CENTER",
        M::LeftTop => "LEFT_TOP",
        M::LeftBottom => "LEFT_BOTTOM",
        M::RightCenter => "RIGHT_CENTER",
        M::RightTop => "RIGHT_TOP",
        M::RightBottom => "RIGHT_BOTTOM",
        M::None => "ZOOM",
    };
    let effect = match fill.effect {
        1 => "GRAY_SCALE",
        2 => "BLACK_WHITE",
        _ => "REAL_PIC",
    };
    format!(
        "<hc:imgBrush mode=\"{mode}\"><hc:img binaryItemIDRef=\"{bin_ref}\" bright=\"{}\" contrast=\"{}\" effect=\"{effect}\" alpha=\"0\"/></hc:imgBrush>",
        fill.brightness, fill.contrast
    )
}

fn shadow(out: &mut String, d: &DrawingObjAttr) {
    let kind = match d.shadow_type {
        1 => "LEFT_TOP",
        2 => "RIGHT_TOP",
        3 => "LEFT_BOTTOM",
        4 => "RIGHT_BOTTOM",
        5 => "CENTER",
        _ => "NONE",
    };
    let _ = write!(
        out,
        "<hp:shadow type=\"{kind}\" color=\"{}\" offsetX=\"{}\" offsetY=\"{}\" alpha=\"{}\"/>",
        color(d.shadow_color).to_hex(),
        d.shadow_offset_x,
        d.shadow_offset_y,
        d.shadow_alpha
    );
}

/// Open `<hp:drawText>` up to where its paragraphs go; returns what closes it.
fn open_text_box(out: &mut String, tb: &RTextBox) -> String {
    let direction = match (tb.list_attr & 0x07, tb.vertical_all) {
        (1, true) => "VERTICALALL",
        (1, false) => "VERTICAL",
        _ => "HORIZONTAL",
    };
    let _ = write!(
        out,
        "<hp:drawText lastWidth=\"{}\" name=\"\" editable=\"0\"><hp:subList id=\"\" textDirection=\"{direction}\" lineWrap=\"BREAK\" vertAlign=\"{}\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">",
        tb.max_width,
        list_align(tb.vertical_align)
    );
    format!(
        "</hp:subList><hp:textMargin left=\"{}\" right=\"{}\" top=\"{}\" bottom=\"{}\"/></hp:drawText>",
        tb.margin_left, tb.margin_right, tb.margin_top, tb.margin_bottom
    )
}

/// `sz` · `pos` · `outMargin` · `shapeComment` — only a shape outside a group has them.
fn placement(out: &mut String, c: &CommonObjAttr) {
    let _ = write!(
        out,
        "<hp:sz width=\"{}\" widthRelTo=\"ABSOLUTE\" height=\"{}\" heightRelTo=\"ABSOLUTE\" protect=\"{}\"/><hp:pos treatAsChar=\"{}\" affectLSpacing=\"0\" flowWithText=\"{}\" allowOverlap=\"{}\" holdAnchorAndSO=\"{}\" vertRelTo=\"{}\" horzRelTo=\"{}\" vertAlign=\"{}\" horzAlign=\"{}\" vertOffset=\"{}\" horzOffset=\"{}\"/><hp:outMargin left=\"{}\" right=\"{}\" top=\"{}\" bottom=\"{}\"/>",
        c.width,
        c.height,
        u8::from(c.size_protect),
        u8::from(c.treat_as_char),
        u8::from(c.flow_with_text),
        u8::from(c.allow_overlap),
        u8::from(c.prevent_page_break != 0),
        vert_rel(c.vert_rel_to),
        horz_rel(c.horz_rel_to),
        vert_align(c.vert_align),
        horz_align(c.horz_align),
        c.vertical_offset,
        c.horizontal_offset,
        c.margin.left,
        c.margin.right,
        c.margin.top,
        c.margin.bottom,
    );
    if !c.description.is_empty() {
        let text = c
            .description
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let _ = write!(out, "<hp:shapeComment>{text}</hp:shapeComment>");
    }
}

/// COLORREF (0x00BBGGRR).
fn color(c: u32) -> Color {
    Color {
        r: c as u8,
        g: (c >> 8) as u8,
        b: (c >> 16) as u8,
        a: 255,
    }
}

/// A line colour as Hangul writes it: `none`, or `#AARRGGBB` when the record has a fourth byte.
fn line_color(c: u32) -> String {
    let rgb = color(c).to_hex();
    match c >> 24 {
        0 => rgb,
        0xFF => "none".to_string(),
        a => format!("#{a:02X}{}", rgb.trim_start_matches('#')),
    }
}

fn list_align(v: VerticalAlign) -> &'static str {
    match v {
        VerticalAlign::Top => "TOP",
        VerticalAlign::Center => "CENTER",
        VerticalAlign::Bottom => "BOTTOM",
    }
}

pub(crate) fn text_wrap(w: TextWrap) -> &'static str {
    match w {
        TextWrap::Square => "SQUARE",
        TextWrap::Tight => "TIGHT",
        TextWrap::Through => "THROUGH",
        TextWrap::TopAndBottom => "TOP_AND_BOTTOM",
        TextWrap::BehindText => "BEHIND_TEXT",
        TextWrap::InFrontOfText => "IN_FRONT_OF_TEXT",
    }
}

pub(crate) fn vert_rel(v: VertRelTo) -> &'static str {
    match v {
        VertRelTo::Paper => "PAPER",
        VertRelTo::Page => "PAGE",
        VertRelTo::Para => "PARA",
    }
}

pub(crate) fn horz_rel(h: HorzRelTo) -> &'static str {
    match h {
        HorzRelTo::Paper => "PAPER",
        HorzRelTo::Page => "PAGE",
        HorzRelTo::Column => "COLUMN",
        HorzRelTo::Para => "PARA",
    }
}

pub(crate) fn vert_align(v: VertAlign) -> &'static str {
    match v {
        VertAlign::Top => "TOP",
        VertAlign::Center => "CENTER",
        VertAlign::Bottom => "BOTTOM",
        VertAlign::Inside => "INSIDE",
        VertAlign::Outside => "OUTSIDE",
    }
}

pub(crate) fn horz_align(h: HorzAlign) -> &'static str {
    match h {
        HorzAlign::Left => "LEFT",
        HorzAlign::Center => "CENTER",
        HorzAlign::Right => "RIGHT",
        HorzAlign::Inside => "INSIDE",
        HorzAlign::Outside => "OUTSIDE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The codes and the tokens Hangul writes for them, from files saved in both formats.
    #[test]
    fn a_picture_fill_keeps_how_it_is_laid_out() {
        let brush = |fill_mode| {
            let fill = ImageFill {
                fill_mode,
                bin_data_id: 1,
                ..Default::default()
            };
            image_brush(&fill, "image1")
        };
        use rhwp::model::style::ImageFillMode as M;
        for (mode, token) in [(M::FitToSize, "TOTAL"), (M::None, "ZOOM")] {
            assert_eq!(
                brush(mode),
                format!(
                    r#"<hc:imgBrush mode="{token}"><hc:img binaryItemIDRef="image1" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/></hc:imgBrush>"#
                )
            );
        }
    }
}
