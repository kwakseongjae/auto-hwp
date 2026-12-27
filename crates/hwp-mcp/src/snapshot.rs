//! In-session change detection. Stream typed, length-delimited values into FNV-1a.
//! The projection deliberately excludes source XML, provenance, layout caches and dirty flags.
//! Shape and image references address the session pools. Only a document digest visits BinData.
use hwp_model::prelude::*;
use std::hash::{Hash, Hasher};

pub(super) struct Snapshot(u64);

#[cfg(test)]
thread_local! {
    pub(super) static HASHED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Hasher for Snapshot {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        #[cfg(test)]
        HASHED_BYTES.with(|n| n.set(n.get() + bytes.len()));
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }

    fn write_usize(&mut self, n: usize) {
        self.write(&(n as u64).to_le_bytes());
    }

    fn write_isize(&mut self, n: isize) {
        self.write(&(n as i64).to_le_bytes());
    }
}

fn rgba(c: Color) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}

impl Snapshot {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }

    pub(super) fn digest(write: impl FnOnce(&mut Self)) -> String {
        let mut h = Self::new();
        write(&mut h);
        format!("fnv1a64:{:016x}", h.finish())
    }

    pub(super) fn add(&mut self, value: impl Hash) {
        value.hash(self);
    }

    fn binary(&mut self, bytes: &[u8]) {
        let mut payload = Self::new();
        payload.write(bytes);
        self.add((bytes.len(), payload.finish()));
    }

    pub(super) fn document(&mut self, doc: &SemanticDoc) {
        self.add(("doc", doc.sections.len()));
        for s in &doc.sections {
            self.page(&s.page);
            self.add(s.page_number.map(|n| {
                (
                    n.start,
                    n.format as u8,
                    n.position as u8,
                    n.prefix,
                    n.suffix,
                    n.dash,
                )
            }));
            self.add(s.page_number_off.map(|off| off as u8));
            self.add(s.decorations.len());
            for d in &s.decorations {
                self.add((d.kind as u8, d.apply as u8));
                self.blocks(&d.blocks);
            }
            self.blocks(&s.blocks);
        }
        self.add(doc.char_shapes.len());
        for c in &doc.char_shapes {
            self.add((
                c.height,
                c.face_id.0,
                c.ratio.0,
                c.spacing.0,
                c.rel_size.0,
                c.offset.0,
            ));
            self.add((
                c.bold,
                c.italic,
                c.underline,
                c.strikeout,
                c.outline,
                c.shadow,
                c.emboss,
                c.engrave,
            ));
            self.add((c.superscript, c.subscript, c.use_kerning, c.use_font_space));
            self.add((
                rgba(c.text_color),
                rgba(c.shade_color),
                rgba(c.underline_color),
                &c.font_family,
                &c.fonts,
                &c.font_panose,
            ));
        }
        self.add(doc.para_shapes.len());
        for p in &doc.para_shapes {
            self.add((
                p.align as u8,
                p.vertical_align as u8,
                p.line_spacing_type as u8,
                p.line_spacing_value,
                p.zero_line_spacing,
            ));
            self.add((
                p.left_margin,
                p.right_margin,
                p.indent,
                p.space_before,
                p.space_after,
                p.break_latin as u8,
                p.break_non_latin as u8,
            ));
            self.add((
                p.widow_orphan,
                p.keep_with_next,
                p.keep_lines,
                p.page_break_before,
                p.numbering_id,
                p.border_fill_id,
            ));
        }
        self.add(doc.bin_data.len());
        for bin in &doc.bin_data {
            self.add((&bin.bin_ref, &bin.kind));
            self.binary(&bin.bytes);
        }
    }

    pub(super) fn page(&mut self, p: &PageSetup) {
        self.add((
            "page",
            p.width,
            p.height,
            p.margin_left,
            p.margin_right,
            p.margin_top,
            p.margin_bottom,
        ));
        self.add((
            p.margin_header,
            p.margin_footer,
            p.margin_gutter,
            p.landscape,
            p.columns,
            p.hide_first_empty_line,
        ));
    }

    fn blocks(&mut self, blocks: &[Block]) {
        self.add(blocks.len());
        for b in blocks {
            self.block(b);
        }
    }

    pub(super) fn block(&mut self, b: &Block) {
        match b {
            Block::Paragraph(p) => {
                self.add((
                    "paragraph",
                    p.id.map(|id| id.0),
                    p.para_shape,
                    &p.para_ref,
                    &p.style_name,
                    p.page_break_before,
                    p.column_break_before,
                    p.is_table_anchor,
                    p.not_a_line,
                ));
                self.add(p.column_layout_before.as_ref().map(|c| {
                    (
                        c.kind as u8,
                        c.direction as u8,
                        &c.widths,
                        &c.gaps,
                        c.separator
                            .map(|e| (rgba(e.color), e.style as u8, e.width_px.to_bits())),
                    )
                }));
                self.add(p.page_number_marks.len());
                for mark in &p.page_number_marks {
                    self.add(std::mem::discriminant(mark));
                    if let PageNumberMark::Restart(n) = mark {
                        self.add(n);
                    }
                }
                self.add(p.runs.len());
                for r in &p.runs {
                    self.add((r.char_shape, &r.char_ref, r.content.len()));
                    for item in &r.content {
                        self.inline(item);
                    }
                }
            }
            Block::Table(t) => {
                self.table_props(t);
                self.add((
                    &t.col_widths,
                    &t.row_heights,
                    t.fixed_row_heights,
                    t.padding,
                    t.height_delta,
                ));
                self.edges(&t.borders);
                self.add(t.caption.is_some());
                if let Some(c) = &t.caption {
                    self.add((
                        c.position as u8,
                        c.spacing,
                        c.width,
                        c.max_width,
                        c.include_margin,
                    ));
                    self.blocks(&c.blocks);
                }
                self.add(t.cells.len());
                for c in &t.cells {
                    self.cell(c);
                }
            }
        }
    }

    fn inline(&mut self, item: &Inline) {
        self.add(std::mem::discriminant(item));
        match item {
            Inline::Text(s) | Inline::Bookmark(s) => self.add(s),
            Inline::Image(i) => self.image(i),
            Inline::Equation(e) => self.add((
                &e.script,
                &e.font,
                e.base_unit,
                e.baseline,
                rgba(e.color),
                e.width,
                e.height,
                e.treat_as_char,
                &e.version,
            )),
            Inline::Chart(c) => self.add((c.width, c.height, c.treat_as_char, &c.rendered_svg)),
            Inline::FieldBegin(f) => self.add((f.id, &f.field_type, &f.command)),
            Inline::FieldEnd(id) => self.add(id),
            Inline::Note(n) => {
                self.add((
                    n.kind as u8,
                    n.number,
                    n.prefix_char,
                    n.suffix_char,
                    n.inst_id,
                ));
                self.blocks(&n.body);
            }
            Inline::Raw(raw) => {
                self.add(&raw.tag);
                self.binary(&raw.bytes);
            }
            Inline::Shape(s) => self.shape(s),
        }
    }

    fn shape(&mut self, s: &ShapeRef) {
        self.add(std::mem::discriminant(&s.kind));
        if let ShapeKind::Other(kind) = &s.kind {
            self.add(kind);
        }
        self.add((
            s.width,
            s.height,
            s.treat_as_char,
            &s.vert_rel_to,
            &s.horz_rel_to,
            &s.vert_align,
            &s.horz_align,
        ));
        self.add((
            s.vert_offset,
            s.horz_offset,
            &s.text_wrap,
            s.out_margin,
            s.group_box,
            s.line_color.map(rgba),
            s.line_width,
            s.line_style as u8,
            s.fill.map(rgba),
        ));
        self.add(s.text_box.is_some());
        if let Some(b) = &s.text_box {
            self.add((b.margin, &b.vert_align));
            self.blocks(&b.body);
        }
        self.add(s.children.len());
        for child in &s.children {
            self.shape(child);
        }
    }

    fn image(&mut self, i: &ImageRef) {
        self.add((&i.bin_ref, i.width, i.height, i.treat_as_char));
    }

    fn edges(&mut self, edges: &[Option<CellEdge>; 4]) {
        for edge in edges {
            self.add(edge.map(|e| (rgba(e.color), e.style as u8, e.width_px.to_bits())));
        }
    }

    pub(super) fn cell(&mut self, c: &Cell) {
        self.add((
            "cell",
            c.row,
            c.col,
            c.row_span,
            c.col_span,
            c.active,
            c.shade_color.map(rgba),
        ));
        self.add((
            c.has_border,
            c.padding,
            c.width,
            c.height_delta,
            c.fill_image.is_some(),
        ));
        if let Some(i) = &c.fill_image {
            self.image(i);
        }
        self.edges(&c.borders);
        self.add(c.attrs.as_ref().map(|a| {
            (
                &a.name,
                (a.protect, a.editable),
                (&a.text_direction, &a.line_wrap, &a.vert_align),
            )
        }));
        self.add(
            c.diagonal
                .map(|d| (d.kind as u8, rgba(d.color), d.width_px.to_bits())),
        );
        self.blocks(&c.blocks);
    }

    pub(super) fn table_props(&mut self, t: &Table) {
        self.add((
            "table",
            t.rows,
            t.cols,
            t.keep_together,
            t.split_over_tall_cells,
            t.repeat_first_row,
            t.repeat_header_off,
            (t.holder_para_shape, t.holder_char_shape),
            t.treat_as_char,
        ));
        let patch = &t.props_override;
        self.add((
            patch.treat_as_char,
            patch.page_break.map(|v| v.token()),
            patch.repeat_header,
        ));
        self.add((
            t.outer_margin_top,
            t.outer_margin_bottom,
            t.outer_margin_left,
            t.outer_margin_right,
        ));
        self.add(t.float_placement.as_ref().map(|f| {
            (
                &f.text_wrap,
                &f.vert_rel_to,
                &f.horz_rel_to,
                &f.vert_align,
                &f.horz_align,
                f.vert_offset,
                f.horz_offset,
                f.z_order,
            )
        }));
    }
}
