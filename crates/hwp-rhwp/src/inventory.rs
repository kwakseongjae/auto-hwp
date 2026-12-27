//! What a document holds, counted by kind, to see what a conversion drops.
//!
//! Both files are read by the same decoder and counted by the same walk, so a kind the writer has no element for, or
//! writes where the decoder does not look, comes out as a smaller number.

use std::collections::BTreeMap;

use hwp_model::prelude::{Error, Result};
use rhwp::model::control::{Control, FieldType};
use rhwp::model::document::Document;
use rhwp::model::paragraph::Paragraph;
use rhwp::model::shape::ShapeObject;
use rhwp::model::style::HeadType;

/// One kind there is less of in the converted file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// The kind, in Korean (the words of the conversion notice).
    pub kind: &'static str,
    pub before: usize,
    pub after: usize,
}

/// The kinds `converted` has fewer of than `original`. Both are whole files, `.hwp` or `.hwpx`.
pub fn conversion_losses(original: &[u8], converted: &[u8]) -> Result<Vec<Loss>> {
    let count = |bytes: &[u8]| {
        rhwp::parse_document(bytes)
            .map(|doc| count(&doc))
            .map_err(|e| Error::Parse(e.to_string()))
    };
    let (before, after) = (count(original)?, count(converted)?);
    Ok(before
        .into_iter()
        .filter_map(|(kind, before)| {
            let after = after.get(kind).copied().unwrap_or(0);
            (after < before).then_some(Loss {
                kind,
                before,
                after,
            })
        })
        .collect())
}

type Counts = BTreeMap<&'static str, usize>;

fn count(doc: &Document) -> Counts {
    let mut counts = Counts::new();
    for section in &doc.sections {
        paragraphs(&section.paragraphs, doc, &mut counts);
    }
    counts
}

fn paragraphs(paras: &[Paragraph], doc: &Document, counts: &mut Counts) {
    let mut add = |kind: &'static str, n: usize| {
        if n > 0 {
            *counts.entry(kind).or_default() += n;
        }
    };
    for p in paras {
        add(
            "글자",
            p.text
                .chars()
                .filter(|c| !c.is_whitespace() && !c.is_control() && *c != '\u{FFFC}')
                .count(),
        );
        let shape = doc.doc_info.para_shapes.get(usize::from(p.para_shape_id));
        match shape.map(|s| s.head_type) {
            Some(HeadType::Bullet) => add("글머리표", 1),
            Some(HeadType::Number) => add("문단 번호", 1),
            Some(HeadType::Outline) => add("개요 번호", 1),
            _ => {}
        }
    }
    for control in paras.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Table(t) => {
                one(counts, "표");
                for cell in &t.cells {
                    let fill = usize::from(cell.border_fill_id)
                        .checked_sub(1)
                        .and_then(|i| doc.doc_info.border_fills.get(i));
                    if fill.is_some_and(|f| f.fill.image.is_some()) {
                        one(counts, "셀 배경 그림");
                    }
                    paragraphs(&cell.paragraphs, doc, counts);
                }
                if let Some(caption) = &t.caption {
                    inside(counts, "캡션", &caption.paragraphs, doc);
                }
            }
            Control::Picture(p) => {
                one(counts, "그림");
                if let Some(caption) = &p.caption {
                    inside(counts, "캡션", &caption.paragraphs, doc);
                }
            }
            Control::Shape(s) => shape(s, doc, counts),
            Control::Header(h) => inside(counts, "머리말", &h.paragraphs, doc),
            Control::Footer(f) => inside(counts, "꼬리말", &f.paragraphs, doc),
            Control::Footnote(n) => inside(counts, "각주", &n.paragraphs, doc),
            Control::Endnote(n) => inside(counts, "미주", &n.paragraphs, doc),
            Control::HiddenComment(c) => inside(counts, "숨은 설명", &c.paragraphs, doc),
            Control::Equation(_) => one(counts, "수식"),
            Control::Form(_) => one(counts, "양식 개체"),
            Control::Hyperlink(_) => one(counts, "하이퍼링크"),
            Control::Bookmark(_) => one(counts, "책갈피"),
            Control::PageNumberPos(_) => one(counts, "쪽 번호"),
            Control::NewNumber(_) => one(counts, "새 번호"),
            Control::AutoNumber(_) => one(counts, "자동 번호"),
            Control::PageHide(_) => one(counts, "감추기"),
            Control::Ruby(_) => one(counts, "덧말"),
            Control::CharOverlap(_) => one(counts, "글자 겹침"),
            Control::ColumnDef(c) if c.column_count > 1 => one(counts, "다단"),
            Control::Field(f) => one(
                counts,
                match f.field_type {
                    FieldType::Hyperlink => "하이퍼링크",
                    FieldType::Bookmark => "책갈피",
                    FieldType::ClickHere => "누름틀",
                    FieldType::Formula => "계산식",
                    FieldType::CrossRef => "상호 참조",
                    FieldType::Memo => "메모",
                    FieldType::MailMerge => "메일 머지",
                    FieldType::TableOfContents => "차례",
                    FieldType::Date | FieldType::DocDate => "날짜",
                    _ => "그 밖의 필드",
                },
            ),
            Control::Unknown(_) => one(counts, "모르는 개체"),
            Control::SectionDef(_) | Control::ColumnDef(_) => {}
        }
    }
}

fn one(counts: &mut Counts, kind: &'static str) {
    *counts.entry(kind).or_default() += 1;
}

fn inside(counts: &mut Counts, kind: &'static str, paras: &[Paragraph], doc: &Document) {
    one(counts, kind);
    paragraphs(paras, doc, counts);
}

fn shape(s: &ShapeObject, doc: &Document, counts: &mut Counts) {
    let (kind, drawing) = match s {
        ShapeObject::Rectangle(s) => ("사각형", Some(&s.drawing)),
        ShapeObject::Ellipse(s) => ("타원", Some(&s.drawing)),
        ShapeObject::Polygon(s) => ("다각형", Some(&s.drawing)),
        ShapeObject::Line(s) if s.connector.is_some() => ("연결선", Some(&s.drawing)),
        ShapeObject::Line(s) => ("선", Some(&s.drawing)),
        ShapeObject::Arc(s) => ("호", Some(&s.drawing)),
        ShapeObject::Curve(s) => ("곡선", Some(&s.drawing)),
        ShapeObject::Group(_) => ("묶음", None),
        ShapeObject::Picture(_) => ("그림", None),
        ShapeObject::Chart(_) => ("차트", None),
        ShapeObject::Ole(_) => ("OLE 개체", None),
    };
    one(counts, kind);
    if let ShapeObject::Group(g) = s {
        g.children.iter().for_each(|c| shape(c, doc, counts));
    }
    if let Some(text) = drawing.and_then(|d| d.text_box.as_ref()) {
        paragraphs(&text.paragraphs, doc, counts);
    }
    if drawing.is_some_and(|d| d.fill.image.is_some()) {
        one(counts, "그림 채움");
    }
    let caption = match s {
        ShapeObject::Group(g) => g.caption.as_ref(),
        ShapeObject::Picture(p) => p.caption.as_ref(),
        _ => drawing.and_then(|d| d.caption.as_ref()),
    };
    if let Some(caption) = caption {
        inside(counts, "캡션", &caption.paragraphs, doc);
    }
}
