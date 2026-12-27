//! OWPML (HWPX) → `SemanticDoc` parser — our own, rhwp-free (the round-trip moat).
//!
//! Subset (M3/M4 foundation): sections → paragraphs (`hp:p`/`hp:run`/`hp:t` text) and
//! tables (`hp:tbl`/`hp:tr`/`hp:tc` with `cellAddr`/`cellSpan` → cell paragraphs). Nesting
//! (table-in-paragraph, paragraph-in-cell) is handled via an explicit block stack. Deeper
//! fidelity (charPr/paraPr pools, images, equations, full passthrough) grows from here.

use crate::package::Package;
use hwp_ingest::limits::{self, DocLimit, HardenedError};
use hwp_model::prelude::*;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

pub mod form;

fn hwpx_prov() -> Provenance {
    Provenance {
        source: Some(SourceFormat::Hwpx),
        raw: None,
    }
}

/// Tag under which the whole original HWPX file is retained for verbatim round-trip.
pub const SOURCE_PART_TAG: &str = "hwpx:source";

/// Parse an HWPX byte buffer into a `SemanticDoc`.
///
/// Round-trip provenance: the entire original file is retained (`SOURCE_PART_TAG`) and each
/// `Section.provenance.raw` holds its original section XML, so the serializer can re-emit
/// untouched parts byte-verbatim and patch only dirty sections.
pub fn parse_semantic(bytes: &[u8]) -> Result<SemanticDoc> {
    let pkg = Package::open(bytes)?;
    let mut doc = SemanticDoc::default();
    // Reserve index 0 as the DEFAULT shape: parsed runs/paragraphs reference index 0 (→ "use the
    // original charPrIDRef/paraPrIDRef, no synthesis"). Op-bus interning therefore allocates edited
    // shapes at index ≥1, so an in-place edit never collides with the unedited runs' index 0.
    doc.char_shapes.push(CharShape::default());
    doc.para_shapes.push(ParaShape::default());
    // P1 (#003): parse the existing header.xml charPr/paraPr pools into typed values, so the editor
    // can read an existing run/paragraph's formatting (e.g. to toggle bold) and the serializer can
    // dedup against real pool entries.
    if let Some(h) = pkg.read_header() {
        doc.header_pools = crate::synth::parse_header_pools(&String::from_utf8_lossy(&h));
    }
    // Batch C (#196): resolve each table/cell against the borderFill pool DURING parse (it needs both
    // the pool AND the section XML's cellSz/borderFillIDRef, only available here). Cloned so the
    // `doc.sections.push` borrow below doesn't conflict with reading `doc.header_pools`.
    let border_pool = doc.header_pools.border.clone();
    doc.passthrough.push(SOURCE_PART_TAG, bytes.to_vec());
    for name in pkg.section_part_names() {
        // `raw` MUST be the exact bytes the reader sees, so per-paragraph byte spans (captured in
        // parse_section) index correctly into it for surgical in-place re-emit.
        let text = String::from_utf8_lossy(&pkg.read_part(&name)?).into_owned();
        let mut section = Section {
            provenance: Provenance {
                source: Some(SourceFormat::Hwpx),
                raw: Some(text.clone().into_bytes()),
            },
            ..Default::default()
        };
        // Table-nesting guard (#014): a pathologically nested table is rejected as a fast, explicit
        // error rather than building an unbounded structure. Legacy path folds it into Error::Parse.
        let mut decos = Vec::new();
        let numbering = parse_section(&text, &mut section.blocks, &mut decos, &border_pool)
            .map_err(|l| Error::Parse(l.to_string()))?;
        section.decorations = decos;
        numbering.apply_to(&mut section, doc.sections.len());
        // Batch B (#196): the real page geometry (size/margins) drives body width/height → correct
        // pagination. Left un-edited (`page_edited` stays false) so the secPr round-trips verbatim.
        if let Some(pg) = parse_page_setup(&text) {
            section.page = pg;
        }
        doc.sections.push(section);
    }
    // Batch A (#196): resolve each run's charPrIDRef / paragraph's paraPrIDRef against the parsed
    // header pools so layout/render read the real formatting (was: all default index 0).
    resolve_shape_pools(&mut doc);
    hwp_model::document::settle_unstored_host_text(&mut doc);
    // Batch D (#196): resolve `<hp:pic>` binary refs → doc.bin_data so the shared renderer embeds the
    // real photos (before: HWPX images never rendered — only .hwp lift populated bin_data).
    resolve_bin_data(&pkg, &mut doc);
    assign_node_ids(&mut doc);
    Ok(doc)
}

/// Hardened variant of [`parse_semantic`] for **untrusted** input (issue #014; the service path,
/// 013 wires it). Mirrors `parse_semantic` byte-for-byte in what it produces, but every boundary
/// fails with the typed [`HardenedError`] (so a service switches on the variant): raw-size /
/// entry-count / cumulative-decompression caps via [`Package::open_guarded`] + `read_part_guarded`,
/// and the table-nesting cap via [`parse_section`]. A parsed doc still owes the caller a
/// post-parse [`limits::check_layout_limits`] pass before layout (that guard is un-wired here per
/// the #010/#013 split — see its docs).
pub fn parse_semantic_guarded(bytes: &[u8]) -> std::result::Result<SemanticDoc, HardenedError> {
    let pkg = Package::open_guarded(bytes)?;
    let mut doc = SemanticDoc::default();
    // Reserve index 0 as the DEFAULT shape (see `parse_semantic`).
    doc.char_shapes.push(CharShape::default());
    doc.para_shapes.push(ParaShape::default());
    if let Some(name) = pkg.header_part_name() {
        if let Ok(h) = pkg.read_part_guarded(&name) {
            doc.header_pools = crate::synth::parse_header_pools(&String::from_utf8_lossy(&h));
        }
    }
    let border_pool = doc.header_pools.border.clone();
    doc.passthrough.push(SOURCE_PART_TAG, bytes.to_vec());
    for name in pkg.section_part_names() {
        let raw = pkg.read_part_guarded(&name)?;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let mut section = Section {
            provenance: Provenance {
                source: Some(SourceFormat::Hwpx),
                raw: Some(text.clone().into_bytes()),
            },
            ..Default::default()
        };
        let mut decos = Vec::new();
        let numbering = parse_section(&text, &mut section.blocks, &mut decos, &border_pool)
            .map_err(HardenedError::Limit)?;
        section.decorations = decos;
        numbering.apply_to(&mut section, doc.sections.len());
        if let Some(pg) = parse_page_setup(&text) {
            section.page = pg;
        }
        doc.sections.push(section);
    }
    resolve_shape_pools(&mut doc);
    hwp_model::document::settle_unstored_host_text(&mut doc);
    resolve_bin_data(&pkg, &mut doc);
    assign_node_ids(&mut doc);
    Ok(doc)
}

/// Batch D (#196): resolve every `<hp:pic>`'s `binaryItemIDRef` → its embedded bytes in
/// `doc.bin_data`, so the shared renderer/HTML export embed the real photo. The `binaryItemIDRef`
/// (e.g. `"image1"`) maps to a package part via `content.hpf`'s `<opf:item id href>` manifest
/// (Hancom writes the BinData parts at the package root, e.g. `BinData/image1.bmp`). Best-effort:
/// an unresolved / unreadable / external image is simply skipped (the pic renders as its stub box).
fn resolve_bin_data(pkg: &Package, doc: &mut SemanticDoc) {
    let mut refs: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for sec in &doc.sections {
        collect_image_refs(&sec.blocks, &mut refs);
        for deco in &sec.decorations {
            collect_image_refs(&deco.blocks, &mut refs);
        }
    }
    if refs.is_empty() {
        return;
    }
    // content.hpf `<opf:item id=".." href="..">` → id→href map (섹션 순서를 읽는 spine 파서와
    // 같은 매니페스트 스캐너를 공유한다 — 표기 규칙이 갈리면 이미지/섹션 해석이 어긋난다).
    let Some(hpf) = pkg.read_content_hpf() else {
        return;
    };
    let href_of = crate::package::manifest_hrefs(&hpf);
    for id in refs {
        let Some(href) = href_of.get(&id) else {
            continue;
        };
        let Ok(bytes) = pkg.read_part(href) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let kind = href
            .rsplit('.')
            .next()
            .filter(|e| !e.is_empty() && e.len() <= 5)
            .unwrap_or("png")
            .to_ascii_lowercase();
        doc.bin_data.push(BinData {
            bin_ref: id,
            bytes,
            kind,
        });
    }
}

/// Collect the `bin_ref` of every `Inline::Image` and cell picture fill (recursing into tables + note bodies).
fn collect_image_refs(blocks: &[Block], out: &mut std::collections::BTreeSet<String>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for r in &p.runs {
                    for inl in &r.content {
                        match inl {
                            Inline::Image(im) => {
                                out.insert(im.bin_ref.clone());
                            }
                            Inline::Note(nr) => collect_image_refs(&nr.body, out),
                            _ => {}
                        }
                    }
                }
            }
            Block::Table(t) => {
                for c in &t.cells {
                    out.extend(c.fill_image.as_ref().map(|im| im.bin_ref.clone()));
                    collect_image_refs(&c.blocks, out);
                }
                if let Some(caption) = &t.caption {
                    collect_image_refs(&caption.blocks, out);
                }
            }
        }
    }
}

/// Assign stable in-memory `NodeId`s to top-level (editable) paragraphs — addressing for in-place
/// edit ops. Derived from document order (not the XML id), so they are stable across a re-parse.
/// Cell paragraphs (source=None) stay unaddressed.
fn assign_node_ids(doc: &mut SemanticDoc) {
    let mut next = 1u64;
    for sec in &mut doc.sections {
        for b in &mut sec.blocks {
            if let Block::Paragraph(p) = b {
                if p.source.is_some() {
                    p.id = Some(NodeId(next));
                    next += 1;
                }
            }
        }
    }
}

/// Batch A (#196): wire the already-parsed `header.xml` charPr/paraPr POOLS into the IR. For every
/// run (all sections + nested cells) resolve its `charPrIDRef` against `header_pools.char`, and for
/// every paragraph resolve its `paraPrIDRef` against `header_pools.para`; give the resolved shape an
/// index in `doc.char_shapes`/`doc.para_shapes` and point the run/paragraph at it, so layout/render
/// read the REAL size/color/bold/align/indent/spacing (before: every run rendered 10pt black + every
/// paragraph left-aligned/no-indent → wrong layout AND pagination).
///
/// #387: ONE index per ORIGINAL header id — never merged by value. The parsed value is lossy (no
/// `<hh:heading>` 글머리표/번호/개요 수준, `condense`, `snapToGrid`, `lineWrap`, `autoSpacing`, 글자
/// `symMark` · `<hh:shadow>` …), so two ids that differ only there used to collapse onto one index, and
/// the serializer — which maps a pool index back to ONE original id for newly emitted content (#356) —
/// then turned a bulleted paragraph into its bullet-less twin. The id itself is the full-fidelity key
/// (the header entry stays byte-verbatim), so it is what identifies a pool shape.
///
/// Each index is recorded in `hwpx_pool_{char,para}_shapes` and its id in `hwpx_pool_{char,para}_ids`;
/// the serializer consults these to re-emit an UNEDITED run/paragraph's ORIGINAL IDRef instead of a
/// lossy re-synthesized copy (round-trip moat). A run/paragraph whose ref is absent from the pool keeps
/// index 0 (the default).
fn resolve_shape_pools(doc: &mut SemanticDoc) {
    // Distinct-field borrows: the walk mutates blocks + the shape pools while READING header_pools.
    let SemanticDoc {
        sections,
        char_shapes,
        para_shapes,
        header_pools,
        hwpx_pool_char_shapes,
        hwpx_pool_para_shapes,
        hwpx_pool_char_ids,
        hwpx_pool_para_ids,
        ..
    } = doc;
    let mut pools = PoolIntern {
        char_shapes,
        para_shapes,
        char_pool: &header_pools.char,
        para_pool: &header_pools.para,
        char_idx: std::collections::BTreeMap::new(),
        para_idx: std::collections::BTreeMap::new(),
    };
    for sec in sections.iter_mut() {
        resolve_blocks(&mut sec.blocks, &mut pools);
    }
    // #542 PR-2: 도형 글상자 본문 문단의 모양 참조도 푼다 — 그려지게 되었으니 기본 모양(0)으로 두면 글자
    // 크기 · 정렬을 잃는다. 본문 · 칸 문단이 다 정해진 **뒤** 따로 돌아, 글상자에서 처음 보는 id 는 맨 뒤에
    // 붙고 기존 번호는 하나도 바뀌지 않는다.
    for sec in sections.iter_mut() {
        resolve_shape_bodies(&mut sec.blocks, &mut pools);
    }
    // #701: 머리말 · 꼬리말 문단도 — 풀지 않아서 글자 크기 · 굵기 · 정렬 없이 그렸다. 같은 까닭으로 맨 뒤에 푼다.
    for sec in sections.iter_mut() {
        for deco in &mut sec.decorations {
            resolve_blocks(&mut deco.blocks, &mut pools);
        }
    }
    for (id, idx) in pools.char_idx {
        hwpx_pool_char_shapes.insert(idx);
        hwpx_pool_char_ids.insert(idx, id);
    }
    for (id, idx) in pools.para_idx {
        hwpx_pool_para_shapes.insert(idx);
        hwpx_pool_para_ids.insert(idx, id);
    }
}

/// The resolve walk's state: the IR shape vectors it appends to, the header pools it reads, and the
/// original id → index maps (#387: one index per id).
struct PoolIntern<'a> {
    char_shapes: &'a mut Vec<CharShape>,
    para_shapes: &'a mut Vec<ParaShape>,
    char_pool: &'a std::collections::BTreeMap<u64, CharShape>,
    para_pool: &'a std::collections::BTreeMap<u64, ParaShape>,
    char_idx: std::collections::BTreeMap<u64, usize>,
    para_idx: std::collections::BTreeMap<u64, usize>,
}

impl PoolIntern<'_> {
    /// Index for original paraPr `id` (allocated on first sight), or `None` when the id is not in the pool.
    fn para(&mut self, id: u64) -> Option<usize> {
        if let Some(&i) = self.para_idx.get(&id) {
            return Some(i);
        }
        let shape = self.para_pool.get(&id)?.clone();
        self.para_shapes.push(shape);
        let i = self.para_shapes.len() - 1;
        self.para_idx.insert(id, i);
        Some(i)
    }

    /// Index for original charPr `id` — see [`PoolIntern::para`].
    fn char(&mut self, id: u64) -> Option<usize> {
        if let Some(&i) = self.char_idx.get(&id) {
            return Some(i);
        }
        let shape = self.char_pool.get(&id)?.clone();
        self.char_shapes.push(shape);
        let i = self.char_shapes.len() - 1;
        self.char_idx.insert(id, i);
        Some(i)
    }
}

fn resolve_blocks(blocks: &mut [Block], pools: &mut PoolIntern) {
    let id_of = |r: Option<&str>| r.and_then(|r| r.trim().parse::<u64>().ok());
    for b in blocks.iter_mut() {
        match b {
            Block::Paragraph(p) => {
                if let Some(idx) = id_of(p.para_ref.as_deref()).and_then(|id| pools.para(id)) {
                    p.para_shape = idx;
                }
                for run in &mut p.runs {
                    if let Some(idx) = id_of(run.char_ref.as_deref()).and_then(|id| pools.char(id))
                    {
                        run.char_shape = idx;
                    }
                    // Recurse into any note bodies (defensive — HWPX-in has none today).
                    for inl in &mut run.content {
                        if let Inline::Note(nr) = inl {
                            resolve_blocks(&mut nr.body, pools);
                        }
                    }
                }
            }
            Block::Table(t) => {
                for c in &mut t.cells {
                    resolve_blocks(&mut c.blocks, pools);
                }
                // #543 — 표 캡션 문단도 칸처럼 모양을 풀어 준다.
                if let Some(caption) = t.caption.as_mut() {
                    resolve_blocks(&mut caption.blocks, pools);
                }
            }
        }
    }
}

/// The 글상자 bodies of every 도형 under `blocks` (group members and nested shapes included): resolve
/// their paragraphs' paraPr/charPr refs like [`resolve_blocks`] does for body paragraphs (#542).
fn resolve_shape_bodies(blocks: &mut [Block], pools: &mut PoolIntern) {
    fn shape(s: &mut ShapeRef, pools: &mut PoolIntern) {
        if let Some(tb) = s.text_box.as_mut() {
            resolve_blocks(&mut tb.body, pools);
            resolve_shape_bodies(&mut tb.body, pools);
        }
        for member in &mut s.children {
            shape(member, pools);
        }
    }
    for b in blocks.iter_mut() {
        match b {
            Block::Paragraph(p) => {
                for inl in p.runs.iter_mut().flat_map(|run| &mut run.content) {
                    if let Inline::Shape(s) = inl {
                        shape(s, pools);
                    }
                }
            }
            Block::Table(t) => {
                for c in &mut t.cells {
                    resolve_shape_bodies(&mut c.blocks, pools);
                }
                if let Some(caption) = t.caption.as_mut() {
                    resolve_shape_bodies(&mut caption.blocks, pools);
                }
            }
        }
    }
}

/// Batch B (#196): read a section's `<hp:secPr>` page geometry — `<hp:pagePr>` width/height +
/// orientation and the page `<hp:margin>` left/right/top/bottom (HWPUNIT) — into a [`PageSetup`],
/// so body width/height (and pagination) are correct. Columns are left at 1 (the default; the
/// typesetter does not split columns yet). `None` when the section has no `<hp:pagePr>`.
fn parse_page_setup(sec_xml: &str) -> Option<PageSetup> {
    let pp = sec_xml.find("<hp:pagePr")?;
    // Bound attr reads to the pagePr OPEN tag (up to its first '>').
    let pp_end = sec_xml[pp..].find('>')? + pp;
    let pp_tag = &sec_xml[pp..pp_end];
    let mut page = PageSetup::default();
    if let Some(w) = tag_attr_i32(pp_tag, "width") {
        page.width = w;
    }
    if let Some(h) = tag_attr_i32(pp_tag, "height") {
        page.height = h;
    }
    // OWPML stores the short/long paper edges in width/height and carries orientation separately:
    // WIDELY=portrait, NARROWLY=landscape. This deliberately mirrors the already-vendored rhwp
    // parser and our serializer; deriving solely from width/height loses mixed-orientation sections.
    page.landscape = tag_attr_str(pp_tag, "landscape")
        .is_some_and(|value| value.eq_ignore_ascii_case("NARROWLY"));
    // #541 — 구역 설정 「빈 줄 감추기」: secPr 안의 `<hp:visibility hideFirstEmptyLine>`.
    let sec_pr_end = sec_xml.find("</hp:secPr>").unwrap_or(sec_xml.len());
    if let Some(v) = sec_xml[..sec_pr_end].find("<hp:visibility") {
        let v_end = sec_xml[v..].find('>').map_or(sec_xml.len(), |e| v + e);
        page.hide_first_empty_line =
            tag_attr_str(&sec_xml[v..v_end], "hideFirstEmptyLine") == Some("1");
    }
    // The page `<hp:margin …/>` lives inside `<hp:pagePr>`; take the first one AFTER the pagePr open.
    if let Some(mrel) = sec_xml[pp_end..].find("<hp:margin") {
        let mstart = pp_end + mrel;
        if let Some(mend_rel) = sec_xml[mstart..].find("/>") {
            let mtag = &sec_xml[mstart..mstart + mend_rel];
            if let Some(v) = tag_attr_i32(mtag, "left") {
                page.margin_left = v;
            }
            if let Some(v) = tag_attr_i32(mtag, "right") {
                page.margin_right = v;
            }
            if let Some(v) = tag_attr_i32(mtag, "top") {
                page.margin_top = v;
            }
            if let Some(v) = tag_attr_i32(mtag, "bottom") {
                page.margin_bottom = v;
            }
            // 이슈 074: 머리말/꼬리말/제본 여백도 본문 상자를 줄인다(본문 위 = top + header,
            // 아래 = bottom + footer, 왼쪽 = left + gutter). 안 읽으면 본문이 실제보다 길어져
            // 쪽수를 과소 계산한다 — benchmark1.hwpx 는 header/footer 가 각 4252 여서 본문
            // 높이를 8504 HWPUNIT(=12.4%) 과대평가했다(본문 68599 를 77103 으로).
            if let Some(v) = tag_attr_i32(mtag, "header") {
                page.margin_header = v;
            }
            if let Some(v) = tag_attr_i32(mtag, "footer") {
                page.margin_footer = v;
            }
            if let Some(v) = tag_attr_i32(mtag, "gutter") {
                page.margin_gutter = v;
            }
        }
    }
    Some(page)
}

/// The `i32` value of attribute `name` (its first occurrence) within a single XML tag substring.
fn tag_attr_i32(tag: &str, name: &str) -> Option<i32> {
    tag_attr_str(tag, name)?.trim().parse().ok()
}

/// The borrowed value of attribute `name` (its first occurrence) within one XML opening tag.
fn tag_attr_str<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let s = tag.find(&pat)? + pat.len();
    let e = tag[s..].find('"')? + s;
    Some(&tag[s..e])
}

struct TblFrame {
    table: Table,
    cell: Option<Cell>,
    /// Byte offset of this table's `<hp:tbl` within the section XML (span start, issue 057).
    start: usize,
    /// Byte offset of the in-progress cell's `<hp:tc` (span start, issue 057).
    cell_start: usize,
    /// #690 — open paragraphs when the in-progress cell started: a paragraph opened at this depth is the
    /// cell's own, a deeper one belongs to an element (text box · caption · note) of one of them.
    cell_para_depth: usize,
    /// Table's own `borderFillIDRef` (표 외곽 테두리) — resolved to `Table::borders` at `</hp:tbl>`.
    border_ref: Option<u64>,
    /// Per-cell geometry (cellAddr/cellSpan + `<hp:cellSz>`) → col_widths/row_heights at `</hp:tbl>`.
    geoms: Vec<CellGeom>,
    /// `<hp:tbl noAdjust>`: 1 = FIXED row heights (apply the stored `<hp:cellSz height>` as a floor);
    /// 0 (auto-fit, the common case) = Hancom re-lays-out rows to CONTENT and ignores the stored nominal
    /// heights — so we must NOT floor them (else single-line rows inflate ~1.6× → +2 pages, #196 gap).
    no_adjust: bool,
    /// The in-progress cell's `borderFillIDRef` (Batch C) — reset at each `</hp:tc>`.
    cur_cell_border: Option<u64>,
    /// The in-progress cell's `<hp:cellSz width height>` (HWPUNIT) — reset at each `</hp:tc>`.
    cur_cell_sz: Option<(i32, i32)>,
    /// The in-progress cell's `hasMargin="1"` flag (its `<hp:cellMargin>` is its OWN padding).
    cur_cell_has_margin: bool,
    /// The open cell's own `<hp:subList>` was read (a later one belongs to a caption or a note in it).
    cur_cell_text_seen: bool,
    /// The in-progress cell's `<hp:cellMargin left right top bottom>` (HWPUNIT).
    cur_cell_margin: Option<[i32; 4]>,
    /// Stored cell lineseg `vertpos` continuity. A decrease means Hancom continued this cell on a
    /// new page; retained only as a render-cache lower bound for clean HWPX input.
    cur_cell_last_vert: Option<i32>,
    cur_cell_page_segments: usize,
    /// #544 — `<hp:tbl textWrap zOrder>`, read into [`Table::float_placement`] at the table's own `<hp:pos>`.
    text_wrap: String,
    z_order: i32,
    /// The table's own `<hp:pos>` (its first, before any cell) was seen — later ones belong to a caption's
    /// or a cell's objects.
    pos_seen: bool,
    /// The table's own `<hp:sz height>`.
    object_height: HwpUnit,
    /// A cell's stored line is not below the one before it: the cell ran on to a next page.
    lines_start_over: bool,
    /// #643 — the table's own `<hp:pos treatAsChar="1">`: it sits IN its host paragraph's line.
    inline: bool,
    /// #543 — open-도형 depth (`shapes.len()`) when this table opened: a `<hp:caption>` at this depth, outside
    /// any cell, picture or equation, is the table's own caption.
    shapes_depth: usize,
    /// #543 — the table's own `<hp:caption>` being read: its attributes, its `<hp:subList>` paragraphs filled
    /// in at `</hp:caption>`.
    caption: Option<TableCaption>,
}

impl TblFrame {
    fn new(table: Table, start: usize, border_ref: Option<u64>, no_adjust: bool) -> Self {
        TblFrame {
            table,
            cell: None,
            start,
            cell_start: 0,
            cell_para_depth: 0,
            border_ref,
            geoms: Vec::new(),
            no_adjust,
            cur_cell_border: None,
            cur_cell_sz: None,
            cur_cell_has_margin: false,
            cur_cell_text_seen: false,
            cur_cell_margin: None,
            cur_cell_last_vert: None,
            cur_cell_page_segments: 0,
            text_wrap: String::new(),
            z_order: 0,
            pos_seen: false,
            object_height: 0,
            lines_start_over: false,
            inline: false,
            shapes_depth: 0,
            caption: None,
        }
    }
}

/// One cell's grid geometry, captured during parse → the table's `col_widths`/`row_heights`
/// (issue #196 Batch C, mirroring the .hwp lift's `derive_col_widths`/`stored_row_heights`).
struct CellGeom {
    row: usize,
    col: usize,
    row_span: usize,
    col_span: usize,
    width: i32,
    height: i32,
}

/// OWPML 도형 요소(#542). 그림(`pic`) · 표 · 수식은 따로 다룬다.
const SHAPE_TAGS: &[&[u8]] = &[
    b"rect",
    b"ellipse",
    b"arc",
    b"polygon",
    b"curve",
    b"line",
    b"connectLine",
    b"textart",
    b"container",
];

/// One in-progress 도형 (#542). The parser only OBSERVES the shape's elements ([`observe_shape`]) —
/// every existing branch still runs for them (the host stays non-simple, its run structural, its
/// `<hp:drawText>` paragraphs stay out of the body stream), so capturing a shape changes nothing else.
struct ShapeAccum {
    shape: ShapeRef,
    /// `<hp:curSz>` — a group member's size (it carries no `<hp:sz>`).
    cur_size: Option<(HwpUnit, HwpUnit)>,
    /// `<hp:orgSz>` and the matrices of `<hp:renderingInfo>`, in order ([`group_member_box`]).
    org_size: Option<(HwpUnit, HwpUnit)>,
    transforms: Vec<[f64; 6]>,
    /// Element depth below the shape element: the shape's own properties (`<hp:sz>`, `<hp:pos>`, …)
    /// are depth 0; anything deeper (a caption's or the text box's content) is not the shape's.
    depth: usize,
    /// This shape's own `<hp:drawText>` is open (its `<hp:subList>` / `<hp:textMargin>` are depth 1).
    in_text_box: bool,
    /// Its own `<hc:fillBrush>` is open (the `<hc:winBrush>` inside is depth 1).
    in_fill: bool,
}

impl ShapeAccum {
    fn open(e: &BytesStart, kind: &[u8]) -> Self {
        let kind = match kind {
            b"rect" => ShapeKind::Rect,
            b"container" => ShapeKind::Container,
            other => ShapeKind::Other(String::from_utf8_lossy(other).into_owned()),
        };
        ShapeAccum {
            shape: ShapeRef {
                kind,
                text_wrap: attr_str(e, b"textWrap").unwrap_or_default(),
                ..Default::default()
            },
            cur_size: None,
            org_size: None,
            transforms: Vec::new(),
            depth: 0,
            in_text_box: false,
            in_fill: false,
        }
    }

    fn finish(mut self) -> ShapeRef {
        if self.shape.width == 0 && self.shape.height == 0 {
            if let Some((w, h)) = self.cur_size {
                self.shape.width = w;
                self.shape.height = h;
            }
        }
        self.shape
    }

    /// A self-closing element that is the shape's own property (depth 0).
    fn own_property(&mut self, e: &BytesStart) {
        let s = &mut self.shape;
        match e.local_name().as_ref() {
            b"sz" => {
                s.width = attr_i32(e, b"width").unwrap_or(0);
                s.height = attr_i32(e, b"height").unwrap_or(0);
            }
            b"curSz" => {
                self.cur_size = Some((
                    attr_i32(e, b"width").unwrap_or(0),
                    attr_i32(e, b"height").unwrap_or(0),
                ))
            }
            b"orgSz" => self.org_size = attr_i32(e, b"width").zip(attr_i32(e, b"height")),
            b"pos" => {
                s.treat_as_char = attr_usize(e, b"treatAsChar") == Some(1);
                s.vert_rel_to = attr_str(e, b"vertRelTo").unwrap_or_default();
                s.horz_rel_to = attr_str(e, b"horzRelTo").unwrap_or_default();
                s.vert_align = attr_str(e, b"vertAlign").unwrap_or_default();
                s.horz_align = attr_str(e, b"horzAlign").unwrap_or_default();
                s.vert_offset = attr_offset(e, b"vertOffset");
                s.horz_offset = attr_offset(e, b"horzOffset");
            }
            b"outMargin" => s.out_margin = edges(e),
            b"lineShape" => {
                s.line_color = attr_str(e, b"color").and_then(|c| Color::from_hex(&c));
                s.line_width = attr_i32(e, b"width").unwrap_or(0);
                s.line_style = crate::synth::line_style_from_token(
                    attr_str(e, b"style").as_deref().unwrap_or("SOLID"),
                );
            }
            _ => {}
        }
    }
}

/// Watch one event for 도형 capture (#542) — read-only toward the rest of the parse. `shapes` holds
/// one entry per open shape element; `None` marks a shape that is not captured (inside a table cell,
/// where the parser already keeps `<hp:drawText>` paragraphs as cell paragraphs — issue 80). A
/// finished shape becomes an [`Inline::Shape`] of the paragraph it sits in (a top-level shape, or one
/// inside another shape's text box); a group member joins its group's `children`.
fn observe_shape(
    ev: &quick_xml::Result<Event>,
    shapes: &mut Vec<Option<ShapeAccum>>,
    paras: &mut [ParaAccum],
    in_cell: bool,
) {
    match ev {
        Ok(Event::Start(e)) => {
            let ln = e.local_name();
            if SHAPE_TAGS.contains(&ln.as_ref()) {
                let captured = !in_cell && shapes.last().is_none_or(|parent| parent.is_some());
                shapes.push(captured.then(|| ShapeAccum::open(e, ln.as_ref())));
                return;
            }
            let Some(Some(acc)) = shapes.last_mut() else {
                return;
            };
            match (acc.depth, ln.as_ref()) {
                (0, b"drawText") => {
                    acc.in_text_box = true;
                    acc.shape.text_box = Some(TextBox::default());
                }
                (0, b"fillBrush") => acc.in_fill = true,
                (1, b"subList") if acc.in_text_box => {
                    if let Some(tb) = acc.shape.text_box.as_mut() {
                        tb.vert_align = attr_str(e, b"vertAlign").unwrap_or_default();
                    }
                }
                _ => {}
            }
            acc.depth += 1;
        }
        Ok(Event::Empty(e)) => {
            let Some(Some(acc)) = shapes.last_mut() else {
                return;
            };
            match (acc.depth, e.local_name().as_ref()) {
                (0, _) => acc.own_property(e),
                (1, b"transMatrix" | b"scaMatrix" | b"rotMatrix") => {
                    let at = |name: &[u8]| attr_str(e, name).and_then(|v| v.parse().ok());
                    let names: [&[u8]; 6] = [b"e1", b"e2", b"e3", b"e4", b"e5", b"e6"];
                    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
                    acc.transforms
                        .push(std::array::from_fn(|i| at(names[i]).unwrap_or(identity[i])));
                }
                (1, b"textMargin") if acc.in_text_box => {
                    if let Some(tb) = acc.shape.text_box.as_mut() {
                        tb.margin = edges(e);
                    }
                }
                (1, b"winBrush") if acc.in_fill => {
                    acc.shape.fill = attr_str(e, b"faceColor").and_then(|c| Color::from_hex(&c));
                }
                _ => {}
            }
        }
        Ok(Event::End(e)) => {
            let ln = e.local_name();
            if SHAPE_TAGS.contains(&ln.as_ref()) {
                let Some(Some(acc)) = shapes.pop() else {
                    return;
                };
                let group_box = acc
                    .org_size
                    .and_then(|size| group_member_box(&acc.transforms, size));
                let mut shape = acc.finish();
                match shapes.last_mut() {
                    Some(Some(parent)) if !parent.in_text_box => {
                        shape.group_box = group_box;
                        parent.shape.children.push(shape);
                    }
                    _ => push_pending(paras, Inline::Shape(shape)),
                }
                return;
            }
            let Some(Some(acc)) = shapes.last_mut() else {
                return;
            };
            acc.depth = acc.depth.saturating_sub(1);
            if acc.depth == 0 && ln.as_ref() == b"fillBrush" {
                acc.in_fill = false;
            }
            // `</hp:drawText>` (now depth 0): its body is handed over where the frame is popped.
        }
        _ => {}
    }
}

/// `<hp:drawText>` closed with its body frame popped: hand the body to the shape that owns it.
fn take_text_box_body(shapes: &mut [Option<ShapeAccum>], body: Vec<Block>) {
    if let Some(Some(acc)) = shapes.last_mut() {
        if acc.in_text_box && acc.depth == 0 {
            acc.in_text_box = false;
            if let Some(tb) = acc.shape.text_box.as_mut() {
                tb.body = body;
            }
        }
    }
}

/// `left` · `right` · `top` · `bottom` attributes as an array (HWPUNIT, 0 when absent).
fn edges(e: &BytesStart) -> [HwpUnit; 4] {
    [
        attr_i32(e, b"left").unwrap_or(0),
        attr_i32(e, b"right").unwrap_or(0),
        attr_i32(e, b"top").unwrap_or(0),
        attr_i32(e, b"bottom").unwrap_or(0),
    ]
}

/// Accumulator for one in-progress `<hp:pic>` — its display size + the referenced binary (D1).
#[derive(Default)]
struct PicAccum {
    bin_ref: Option<String>, // <hc:img binaryItemIDRef>
    width: i32,              // <hp:sz width> (HWPUNIT)
    height: i32,             // <hp:sz height>
}

/// Accumulator for one in-progress `<hp:equation>` — its display attrs (open tag) + the `<hp:script>`
/// body text. Mirrors [`PicAccum`]: the open tag arms it, the children fill it, `</hp:equation>`
/// builds the [`EquationRef`].
///
/// The script is HWP's equation markup and OWPML's `<hp:script>` is the SAME language, so it rides
/// through verbatim (no transcode) — exactly what the .hwp lift (`lift_equation`) does.
#[derive(Default)]
struct EqAccum {
    script: String,
    font: String,
    base_unit: u32,
    baseline: i16,
    color: Color,
    width: i32,  // <hp:sz width> (HWPUNIT)
    height: i32, // <hp:sz height>
    treat_as_char: bool,
    version: String,
}

impl EqAccum {
    /// `<hp:equation version baseLine textColor baseUnit font …>` → the display attrs. Every one is
    /// optional; the serializer (`emit_equation`) substitutes 한컴's defaults for the empty/zero ones,
    /// so a sparsely-attributed equation still round-trips.
    fn from_attrs(e: &BytesStart) -> EqAccum {
        EqAccum {
            font: attr_str(e, b"font").unwrap_or_default(),
            base_unit: attr_i32(e, b"baseUnit").unwrap_or(0).max(0) as u32,
            baseline: attr_i32(e, b"baseLine")
                .unwrap_or(0)
                .clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            // `Color::default()` 는 알파 0(투명)이라 수식 기본색으로는 틀리다 — 불투명 검정.
            color: attr_str(e, b"textColor")
                .and_then(|s| Color::from_hex(&s))
                .unwrap_or(Color {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                }),
            version: attr_str(e, b"version").unwrap_or_default(),
            treat_as_char: true,
            ..Default::default()
        }
    }

    fn into_ref(self) -> EquationRef {
        EquationRef {
            script: self.script,
            font: self.font,
            base_unit: self.base_unit,
            baseline: self.baseline,
            color: self.color,
            width: self.width,
            height: self.height,
            treat_as_char: self.treat_as_char,
            version: self.version,
            // 파생 캐시 — rhwp 의 수식 엔진이 필요하고 이 크레이트는 rhwp 를 모른다(wasm 대상).
            // `None` = 예전과 바이트동일한 스텁 박스 폴백이라 순수 가산이다.
            rendered_svg: None,
        }
    }
}

/// Accumulator for one in-progress `<hp:fieldBegin>` — its id/type plus the `Command` string param
/// (a hyperlink's URL, a click-here's guide payload …). `</hp:fieldBegin>` builds the marker.
#[derive(Default)]
struct FieldAccum {
    id: u32,
    field_type: String,
    command: String,
}

impl FieldAccum {
    /// `<hp:fieldBegin id type …>`. `id` is what the matching `<hp:fieldEnd beginIDRef>` references,
    /// so it must ride through unchanged (the pairing is what makes the range meaningful).
    fn from_attrs(e: &BytesStart) -> FieldAccum {
        FieldAccum {
            id: attr_u64(e, b"id").unwrap_or(0) as u32,
            field_type: attr_str(e, b"type").unwrap_or_default(),
            command: String::new(),
        }
    }

    fn into_marker(self) -> FieldMarker {
        FieldMarker {
            id: self.id,
            field_type: self.field_type,
            command: self.command,
        }
    }
}

/// Accumulator for one in-progress `<hp:p>` (runs + its source provenance).
#[derive(Default)]
struct ParaAccum {
    start: usize,                              // byte offset of `<hp:p` in the section XML
    para_pr: Option<String>,                   // paraPrIDRef
    style: Option<String>,                     // styleIDRef
    id: Option<String>,                        // XML id string
    simple: bool,                              // only hp:run/hp:t children seen so far
    runs: Vec<Run>,                            // flushed runs
    cur_run: Option<(Option<String>, String)>, // open run (charPrIDRef, text)
    /// Byte offset of the OPEN run's `<hp:run` in the section XML (W4.2 — text-zone addressing).
    cur_run_start: usize,
    /// The OPEN run holds a structural child (secPr/ctrl/pic/equation/…) → its XML can only be
    /// re-emitted verbatim, so it must stay OUTSIDE the editable text zone (W4.2).
    cur_run_structural: bool,
    /// 1:1 with `runs` — each flushed run's XML span + structural flag (W4.2).
    run_meta: Vec<RunMeta>,
    /// Non-text inlines parsed inside the OPEN run, in DOCUMENT ORDER: `<hp:pic>` (D1),
    /// `<hp:footNote>`/`<hp:endNote>`, `<hp:equation>`, `<hp:fieldBegin>`/`<hp:fieldEnd>`.
    /// One ordered list (not per-kind lists) because field markers only mean anything in order —
    /// a `FieldEnd` that floats ahead of its `FieldBegin` would invert a hyperlink range.
    pending: Vec<Inline>,
    hosts_table: bool, // `<hp:tbl>` 를 품었다 → 표 앵커 후보
    /// `<hp:p pageBreak="1">` — 이 문단 **앞에서** 쪽을 나눈다(한글 "쪽 나누기 앞에서"). 문단
    /// PER-INSTANCE 속성이라 공유 `paraPr`(`pageBreakBefore`)로는 표현할 수 없다 — 정부 양식류가
    /// 장/절을 새 쪽에서 시작시키는 주 수단이라 이걸 버리면 쪽수가 그만큼 모자란다(이슈 080).
    page_break: bool,
    /// 이 문단 안의 쪽 번호 제어(`<hp:pageNum>` · `<hp:newNum numType="PAGE">` · `<hp:pageHiding
    /// hidePageNum="1">`) — 문서 순서. 조판이 이 문단이 놓인 쪽에서 효력을 낸다.
    page_number_marks: Vec<PageNumberMark>,
    /// 첫 자기 닫힘 런 `<hp:run charPrIDRef="N"/>` 의 글자 모양 참조(#536 — 속성이 없으면 `Some(None)`). 문단이
    /// 끝날 때까지 다른 런이 없으면(빈 문단) 이 런 하나를 빈 런으로 남긴다 — 빈 줄의 높이는 그 글자 크기다.
    empty_run: Option<Option<String>>,
    /// #645 — the paragraph's stored `<hp:lineseg>` (`textpos` · `horzpos` · `horzsize`), in order.
    stored_lines: Vec<StoredLine>,
    /// #645 — a `<hp:tab/>` was read: Hangul's `textpos` counts a tab in more than one unit, so the stored line starts
    /// are not character indices and are not kept. `<hp:fwSpace/>`, `<hp:nbSpace/>` and `<hp:lineBreak/>` are one
    /// unit, like any character.
    has_tab: bool,
    /// #690 — `Some` for a table-cell paragraph and a top-level one: its non-text elements so far.
    cell: Option<CellParaAccum>,
    /// #643 — whether the LAST table this paragraph hosts (outside any table) sits in its line
    /// (`<hp:pos treatAsChar="1">`, not floating). `None` = hosts no such table.
    host_inline: Option<bool>,
    /// #643 — the paragraph's first stored `<hp:lineseg>` `spacing` when the paragraph is outside any table.
    first_line_spacing: Option<i32>,
    /// #647 — characters of this paragraph's text read up to the close of the last table it hosts directly:
    /// the text after that mark and before the next table is the gap Hangul lays between them on the line.
    host_text_mark: usize,
}

/// #690 — a table-cell paragraph's non-text elements, collected while it is open ([`CellParaSource`]).
#[derive(Default)]
struct CellParaAccum {
    /// The paragraph sits inside an element of another paragraph of the cell (text box · picture caption).
    nested: bool,
    elements: Vec<CellElement>,
    /// The element being read, and the XML depth it opened at.
    open: Option<(CellElement, usize)>,
}

/// Inline elements that ARE text (the parser reads them as one character each).
const TEXT_ELEMENTS: &[&[u8]] = &[b"fwSpace", b"nbSpace", b"tab", b"lineBreak"];

/// Elements that show nothing of their own at their position.
const MARKER_ELEMENTS: &[&[u8]] = &[
    b"bookmark",
    b"pageNum",
    b"newNum",
    b"pageHiding",
    b"pageNumCtrl",
    b"colPr",
    b"secPr",
    b"header",
    b"footer",
    b"indexmark",
    b"hiddenComment",
    b"markpenBegin",
    b"markpenEnd",
    b"titleMark",
    b"insertBegin",
    b"insertEnd",
    b"deleteBegin",
    b"deleteEnd",
];

/// A [`CellElement`]'s name and role, from the element that says what it is (the child of a `<hp:ctrl>`).
fn cell_element_kind(e: &BytesStart) -> (String, CellElementRole) {
    let local = e.local_name();
    let name = String::from_utf8_lossy(local.as_ref()).into_owned();
    match local.as_ref() {
        b"tbl" => (name, CellElementRole::Table),
        b"fieldBegin" => (
            format!("{name}:{}", attr_str(e, b"type").unwrap_or_default()),
            CellElementRole::FieldBegin(attr_u64(e, b"id").unwrap_or(0) as u32),
        ),
        b"fieldEnd" => (
            name,
            CellElementRole::FieldEnd(attr_u64(e, b"beginIDRef").unwrap_or(0) as u32),
        ),
        other if MARKER_ELEMENTS.contains(&other) => (name, CellElementRole::Marker),
        _ => (name, CellElementRole::Object),
    }
}

/// The non-text [`Inline`]s read into the paragraph so far.
fn inline_objects_so_far(p: &ParaAccum) -> usize {
    p.runs
        .iter()
        .flat_map(|r| &r.content)
        .filter(|i| !matches!(i, Inline::Text(_)))
        .count()
        + p.pending.len()
}

/// #690 — BEFORE an element (`<x …>` or `<x …/>`) is parsed: when it is a direct child of a table-cell
/// paragraph, its run or its `<hp:t>`, and is not text, start recording it. Read-only toward the parse.
fn open_cell_element(
    e: &BytesStart,
    empty: bool,
    pos: usize,
    depth: usize,
    in_t: bool,
    paras: &mut [ParaAccum],
) {
    let Some(p) = paras.last_mut() else { return };
    let Some(cell) = p.cell.as_mut() else { return };
    let local = e.local_name();
    let name = local.as_ref();
    if let Some((el, at_depth)) = cell.open.as_mut() {
        // The first child of a `<hp:ctrl>` says which control it is.
        if el.name == "ctrl" && depth == *at_depth + 1 {
            (el.name, el.role) = cell_element_kind(e);
        }
        return;
    }
    if matches!(name, b"p" | b"run" | b"t" | b"linesegarray" | b"lineseg")
        || (empty && TEXT_ELEMENTS.contains(&name))
    {
        return;
    }
    let (kind, role) = cell_element_kind(e);
    let at = para_text_so_far(p).chars().count();
    let inlines = inline_objects_so_far(p); // until closed: how many came BEFORE it
    let place = match (&p.cur_run, in_t) {
        (Some(_), true) => CellElementPlace::Text,
        (Some(_), false) => CellElementPlace::Run,
        (None, _) => CellElementPlace::Paragraph,
    };
    let char_ref = p.cur_run.as_ref().and_then(|(r, _)| r.clone());
    if let Some(cell) = p.cell.as_mut() {
        cell.open = Some((
            CellElement {
                at,
                span: (pos, pos),
                name: kind,
                role,
                char_ref,
                place,
                inlines,
            },
            depth,
        ));
    }
}

/// #690 — AFTER an element at `depth` was parsed to its end (`end` = the byte past it).
fn close_cell_element(end: usize, depth: usize, paras: &mut [ParaAccum]) {
    let Some(p) = paras.last_mut() else { return };
    let Some((mut el, _)) = p
        .cell
        .as_mut()
        .and_then(|c| c.open.take_if(|(_, d)| *d == depth))
    else {
        return;
    };
    el.span.1 = end;
    el.inlines = inline_objects_so_far(p).saturating_sub(el.inlines);
    if let Some(cell) = p.cell.as_mut() {
        cell.elements.push(el);
    }
}

/// #647 — the paragraph's text read so far (flushed runs, then the open run).
fn para_text_so_far(p: &ParaAccum) -> String {
    let mut text = String::new();
    for run in &p.runs {
        for inl in &run.content {
            if let Inline::Text(t) = inl {
                text.push_str(t);
            }
        }
    }
    if let Some((_, t)) = p.cur_run.as_ref() {
        text.push_str(t);
    }
    text
}

/// 글도 품은 표 호스트 문단이 닫힐 때: 한컴이 저장한 줄로 표가 글과 다른 줄에 앉는지 보고 그 문단의 표들
/// (`blocks` 끝에 이어진 표)에 적는다. 표가 제 줄을 따로 쓰면 그 줄도 다른 줄처럼 줄 간격을 갖는다 — 다음 줄 · 다음
/// 문단은 `vertpos + vertsize + spacing` 에서 시작한다(#643 은 글 없는 호스트만 실었다).
///
/// - 글이 모두 표 앞에 있고 표가 다음 줄에서 시작 → [`Table::below_host_text`](조판이 글을 먼저 놓는다).
/// - 글이 모두 표 뒤에 있고 다음 줄에서 시작 → 차례는 그대로(표 → 글), 간격만 싣는다.
/// - 표와 글이 한 줄에 섞였거나 표 앞뒤에 다 글이 있으면 그대로 둔다.
///
/// 저장된 줄이 없으면 표시만 남기고 폭으로 다시 본다([`hwp_model::document::settle_unstored_host_text`]). 답: 표가 글 아래 줄인가.
fn settle_text_host_tables(p: &ParaAccum, blocks: &mut [Block]) -> bool {
    let first = blocks
        .iter()
        .rposition(|b| !matches!(b, Block::Table(t) if t.src_span.is_some_and(|s| s.0 >= p.start)))
        .map_or(0, |i| i + 1);
    let hosted = &mut blocks[first..];
    let line = text_host_line(p);
    let mut below = false;
    for b in hosted.iter_mut() {
        if let Block::Table(t) = b {
            t.below_host_text &= matches!(line, Some((true, _)));
            below |= t.below_host_text;
        }
    }
    if let (Some((_, Some(spacing))), Some(Block::Table(t))) = (line, hosted.last_mut()) {
        if p.host_inline == Some(true) || t.below_host_text {
            t.host_line_stored = true;
            if t.source_anchor_spacing_after == 0 {
                t.source_anchor_spacing_after = spacing;
            }
        }
    }
    below
}

/// 글도 품은 호스트 문단에서 표가 제 줄을 따로 쓰는가: `(글이 표 위인가, 그 표 줄의 저장 간격)`. 간격 `None` = 저장된
/// 줄이 없다(표 앞의 글일 때만 답한다). 표가 글과 한 줄을 쓰거나 가를 수 없으면 `None`.
fn text_host_line(p: &ParaAccum) -> Option<(bool, Option<i32>)> {
    let elements = &p.cell.as_ref()?.elements;
    let table_at = |e: &&CellElement| e.role == CellElementRole::Table;
    let (first, last) = (
        elements.iter().find(table_at)?.at,
        elements.iter().rfind(table_at)?.at,
    );
    let text: Vec<char> = para_text_so_far(p).chars().collect();
    let visible = |c: &char| !c.is_whitespace();
    // 한글의 `textpos`: 글자는 UTF-16 길이, 탭과 개체 · 제어는 여덟 자리.
    let units = |at: usize, with_elements_at: bool| -> u32 {
        let chars: usize = text[..at.min(text.len())]
            .iter()
            .map(|&c| if c == '\t' { 8 } else { c.len_utf16() })
            .sum();
        let before = elements
            .iter()
            .filter(|e| e.at < at || (with_elements_at && e.at == at))
            .count();
        (chars + 8 * before) as u32
    };
    let above = text[..first.min(text.len())].iter().rposition(visible);
    let below = text[first.min(text.len())..]
        .iter()
        .position(visible)
        .map(|i| first + i);
    let lines = &p.stored_lines;
    // `from` 다음, `to` 까지에서 시작하는 줄이 있는가.
    let breaks = |from: u32, to: u32| lines.iter().any(|l| l.text_pos > from && l.text_pos <= to);
    match (above, below) {
        (Some(_), None) if lines.is_empty() => Some((true, None)),
        (Some(text_end), None) => {
            breaks(units(text_end, true), units(first, true)).then(|| (true, lines.last()))
        }
        (None, Some(text_start)) if text_start >= last => {
            breaks(units(last, false), units(text_start, true)).then(|| (false, lines.first()))
        }
        _ => None,
    }
    .map(|(above, line)| (above, line.map(|l| l.spacing)))
}

/// `<hp:pageNum>` → 쪽 번호 위치. 원문자 등은 표기 문자열을 코퍼스로 확인하지 못해 끈다.
fn read_page_num(facts: &mut PageNumberFacts, e: &BytesStart) -> Option<PageNumberMark> {
    let unread = |facts: &mut PageNumberFacts| {
        facts.turn_off(PageNumberOff::UnreadValue);
        None
    };
    let position = match attr_str(e, b"pos").as_deref() {
        Some("NONE") => PageNumberPosition::None,
        Some("TOP_LEFT") => PageNumberPosition::TopLeft,
        Some("TOP_CENTER") => PageNumberPosition::TopCenter,
        Some("TOP_RIGHT") => PageNumberPosition::TopRight,
        Some("BOTTOM_LEFT") => PageNumberPosition::BottomLeft,
        Some("BOTTOM_CENTER") => PageNumberPosition::BottomCenter,
        Some("BOTTOM_RIGHT") => PageNumberPosition::BottomRight,
        Some("OUTSIDE_TOP") => PageNumberPosition::OutsideTop,
        Some("OUTSIDE_BOTTOM") => PageNumberPosition::OutsideBottom,
        Some("INSIDE_TOP") => PageNumberPosition::InsideTop,
        Some("INSIDE_BOTTOM") => PageNumberPosition::InsideBottom,
        _ => return unread(facts),
    };
    let format = match attr_str(e, b"formatType").as_deref() {
        Some("DIGIT") | None => PageNumberFormat::Digit,
        Some("ROMAN_CAPITAL") => PageNumberFormat::RomanUpper,
        Some("ROMAN_SMALL") => PageNumberFormat::RomanLower,
        Some("LATIN_CAPITAL") => PageNumberFormat::LatinUpper,
        Some("LATIN_SMALL") => PageNumberFormat::LatinLower,
        Some(_) => return unread(facts),
    };
    let side = attr_str(e, b"sideChar").unwrap_or_default();
    let mut chars = side.chars();
    let dash = match (chars.next(), chars.next()) {
        (None, _) => None,
        (Some(ch), None) => Some(ch),
        _ => return unread(facts),
    };
    facts.add_position(PageNumberDecoration {
        start: std::num::NonZeroU16::MIN,
        format,
        position,
        prefix: None,
        suffix: None,
        dash,
    });
    Some(PageNumberMark::Show)
}

/// `<hp:newNum numType="PAGE">` → 새 번호. 각주 · 그림 번호 등은 쪽 번호와 무관하다.
fn read_new_num(facts: &mut PageNumberFacts, e: &BytesStart) -> Option<PageNumberMark> {
    if attr_str(e, b"numType").as_deref() != Some("PAGE") {
        return None;
    }
    match attr_usize(e, b"num")
        .and_then(|num| u16::try_from(num).ok())
        .and_then(std::num::NonZeroU16::new)
    {
        Some(num) => Some(PageNumberMark::Restart(num)),
        None => {
            facts.turn_off(PageNumberOff::UnreadValue);
            None
        }
    }
}

/// `<hp:startNum page>`(secPr) — 구역 시작 쪽 번호. 없으면 0(이어 세기).
fn read_start_num(facts: &mut PageNumberFacts, e: &BytesStart) {
    match attr_usize(e, b"page").map(u16::try_from) {
        None => facts.start_page = 0,
        Some(Ok(page)) => facts.start_page = page,
        Some(Err(_)) => facts.turn_off(PageNumberOff::UnreadValue),
    }
}

/// One flushed run's provenance — where its XML lives and whether it is verbatim-only (W4.2).
#[derive(Clone, Copy, Default)]
struct RunMeta {
    /// `[start, end)` of `<hp:run>…</hp:run>` in the section XML; `None` for a SYNTHETIC run (an
    /// object parsed outside any `<hp:run>`) — such a run can never be addressed, so its presence
    /// disqualifies the whole paragraph from the text-zone lane.
    span: Option<(usize, usize)>,
    /// The run carries a structural child → keep its bytes, never rebuild it from the AST.
    structural: bool,
}

/// 본문이 아닌 서브바디 프레임(머리말/꼬리말/각주/미주/필드 본문/도형글). 여는 태그에서 `blocks` 스택에
/// 프레임을 밀고 이 값을 함께 쌓아, 닫는 태그에서 어디로 보낼지를 결정한다 — `<hp:tc>` 와 같은 규율.
enum SubFrame {
    Deco {
        kind: DecoKind,
        apply: ApplyPage,
    },
    Note {
        kind: NoteKind,
        number: u16,
        prefix_char: u16,
        suffix_char: u16,
        inst_id: u32,
    },
    /// `<hp:fieldBegin>` 안의 `<hp:subList>` (한컴 메모 풍선 등). 셀/본문 조판에 넣으면 안 된다.
    FieldBody,
    /// 도형 텍스트상자(`<hp:drawText><hp:subList>`)·표 캡션(`<hp:caption><hp:subList>`).
    /// 한컴은 본문 문단 스트림에 넣지 않는다(overlay / 표 부속). 프레임이 없으면 그 안의
    /// `<hp:p>` 가 섹션 루트로 새어 문단 짝이 밀리고 쪽수가 늘어난다(이슈 80: 재난안전 +82문단).
    Overlay,
    /// `<hp:hiddenComment>` (한/글의 숨은 설명): 화면에도 인쇄에도 나오지 않는 글이라 읽고 버린다. 원본
    /// 바이트는 호스트 문단이 지킨다 (#707).
    Hidden,
}

/// `<hp:p pageBreak="…">` 을 불리언으로 (이슈 080). OWPML 은 `0|1` 을 쓰지만 일부 변환기가
/// `true` 를 쓰기도 한다. **`<hp:tbl pageBreak="CELL|TABLE|NONE">` 과는 다른 속성**이라
/// (표가 쪽을 넘을 때 어떻게 쪼개는지) 이 helper 는 문단 태그에서만 부른다.
fn is_page_break_attr(v: Option<&str>) -> bool {
    matches!(
        v.unwrap_or("").trim().to_ascii_lowercase().as_str(),
        "1" | "true"
    )
}

/// `<hp:header applyPageType="BOTH|EVEN|ODD">` → [`ApplyPage`] (미지정/미상은 BOTH).
fn apply_page(v: Option<&str>) -> ApplyPage {
    match v.unwrap_or("").trim().to_ascii_uppercase().as_str() {
        "EVEN" => ApplyPage::Even,
        "ODD" => ApplyPage::Odd,
        _ => ApplyPage::Both,
    }
}

/// 한글's default thin cell-border stroke width (device px), synthesized to RECOVER a table grid on a
/// **border-stripped** HWPX. Some lossy hwp→hwpx converters (e.g. 독스헌터) rewrite EVERY cell's
/// borderFill to all-NONE, dropping the table lines the source .hwp — and its reference PDF — still
/// draw; our faithful parse then renders the table borderless. 0.12mm ≈ 0.5px is 한글's default 표
/// (table) cell line weight (mirrors `synth::border_width_from_token`'s "0.12 mm" row). Tunable here.
///
/// This is a RENDER-ONLY recovery, NOT spec behavior: the synthesized border lives only in the render
/// IR. The original all-NONE `borderFillIDRef` is never written back — an unedited table re-serializes
/// byte-verbatim through the `src_span` round-trip moat, so no fabricated border is ever saved.
const RECOVERED_BORDER_WIDTH_PX: f64 = 0.5;

/// The default edge applied to every side of a stripped table's cells (see [`RECOVERED_BORDER_WIDTH_PX`]).
fn recovered_default_edge() -> CellEdge {
    CellEdge {
        color: Color {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        },
        style: LineStyle::Solid,
        width_px: RECOVERED_BORDER_WIDTH_PX,
    }
}

/// The border-stripped-conversion fingerprint: EVERY active cell is borderless AND the table holds ≥2
/// active cells (an actual grid). A single visible edge anywhere — a per-edge style other than 선없음,
/// or the legacy `has_border` box — means the table carries a genuine design → left 100% UNTOUCHED.
/// The ≥2-cell floor skips degenerate single-cell frames (including a 1×1 자가진단표 wrapper, whose
/// borderless outer cell is intentional): there is no grid to recover in one cell, and firing there
/// would fabricate an outer box the file never implied. Shade/diagonal are ignored here (a shaded or
/// diagonal-decorated borderless cell still counts as "no border edge").
fn table_is_border_stripped(cells: &[Cell]) -> bool {
    let mut active = 0usize;
    for c in cells {
        if !c.active {
            continue;
        }
        active += 1;
        if c.has_border {
            return false;
        }
        if c.borders
            .iter()
            .any(|e| matches!(e, Some(edge) if edge.style != LineStyle::None))
        {
            return false;
        }
    }
    active >= 2
}

/// Synthesize 한글's default thin grid on a fingerprinted stripped table: set all four edges of every
/// active cell to [`recovered_default_edge`] and flag `has_border`, so `place.rs` draws a full grid
/// through the SAME per-edge path a real .hwp border flows through. Shade and diagonals are left
/// untouched (they already resolved correctly). No `dirty`/`src_span` is touched → serialization is
/// unaffected and the original NONE borderFills persist on save.
fn recover_stripped_borders(cells: &mut [Cell]) {
    let edge = recovered_default_edge();
    for c in cells.iter_mut() {
        if c.active {
            c.borders = [Some(edge); 4];
            c.has_border = true;
            c.borders_recovered = true;
        }
    }
}

/// Parse one section's XML into `out` (body blocks) and `decos` (머리말/꼬리말). Returns
/// `Err(DocLimit::TableNestingTooDeep)` if table-in-table nesting exceeds
/// [`limits::MAX_TABLE_NESTING`] — the concrete "XML depth counter" for the only nesting that grows
/// unbounded structures. All other malformation is tolerated (best-effort parse); the reader stops
/// at the first hard error/EOF as before.
pub(crate) fn parse_section(
    xml: &str,
    out: &mut Vec<Block>,
    decos: &mut Vec<PageDecoration>,
    borders: &std::collections::BTreeMap<u64, BorderFillDef>,
) -> std::result::Result<PageNumberFacts, DocLimit> {
    let mut reader = Reader::from_str(xml);
    let mut numbering = PageNumberFacts::default();
    // 닫힌 최상위 문단 수 — 0 이면 지금 구역의 첫 최상위 문단 안이다.
    let mut top_paragraphs_closed = 0usize;
    // Stack of block containers (section, then nested table-cell / header / note sublists).
    let mut blocks: Vec<Vec<Block>> = vec![Vec::new()];
    let mut tbls: Vec<TblFrame> = Vec::new();
    // 머리말/꼬리말/각주 프레임 스택 — `<hp:tc>` 와 1:1 대응(열 때 blocks 프레임 push, 닫을 때 pop).
    let mut subs: Vec<SubFrame> = Vec::new();
    // Stack of in-progress paragraphs (a cell paragraph nests inside a table inside an outer para).
    let mut paras: Vec<ParaAccum> = Vec::new();
    let mut in_t = false;
    // In-progress `<hp:pic>` (D1) — captures its display size + binary ref between pic open/close.
    let mut pic: Option<PicAccum> = None;
    // In-progress `<hp:equation>` + whether we're inside its `<hp:script>` text.
    let mut eq: Option<EqAccum> = None;
    let mut in_script = false;
    // In-progress `<hp:fieldBegin>` + whether we're inside its `Command` `<hp:stringParam>`.
    let mut field: Option<FieldAccum> = None;
    let mut in_field_cmd = false;
    // 열린 도형 요소 스택(#542) — `observe_shape` 가 본다. 나머지 파싱은 이 스택을 모른다.
    let mut shapes: Vec<Option<ShapeAccum>> = Vec::new();
    let mut depth = 0usize; // open XML elements (#690)

    loop {
        let pos_before = reader.buffer_position() as usize; // lands on '<' of the upcoming tag (qxml 0.37)
        let ev = reader.read_event();
        observe_shape(
            &ev,
            &mut shapes,
            &mut paras,
            tbls.last().is_some_and(|f| f.cell.is_some()),
        );
        // #690 — the XML depth of the element this event opens or closes (its parent's children count from
        // the same number), and whether the event ends an element there.
        let mut ends_element = false;
        match &ev {
            Ok(Event::Start(e)) => {
                open_cell_element(e, false, pos_before, depth, in_t, &mut paras);
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                open_cell_element(e, true, pos_before, depth, in_t, &mut paras);
                ends_element = true;
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                ends_element = true;
            }
            _ => {}
        }
        match ev {
            Ok(Event::Start(e)) => {
                let ln = e.local_name();
                match ln.as_ref() {
                    b"p" => paras.push(ParaAccum {
                        cell: match tbls.last().filter(|f| f.cell.is_some()) {
                            Some(f) => Some(CellParaAccum {
                                nested: paras.len() != f.cell_para_depth,
                                ..Default::default()
                            }),
                            None => paras.is_empty().then(CellParaAccum::default),
                        },
                        start: pos_before,
                        para_pr: attr_str(&e, b"paraPrIDRef"),
                        style: attr_str(&e, b"styleIDRef"),
                        id: attr_str(&e, b"id"),
                        simple: true,
                        page_break: is_page_break_attr(attr_str(&e, b"pageBreak").as_deref()),
                        ..Default::default()
                    }),
                    b"run" => {
                        if let Some(p) = paras.last_mut() {
                            flush_run(p, None); // unclosed previous run → no addressable span
                            p.cur_run = Some((attr_str(&e, b"charPrIDRef"), String::new()));
                            p.cur_run_start = pos_before;
                            p.cur_run_structural = false;
                        }
                    }
                    b"t" => in_t = true,
                    b"subList"
                        if tbls
                            .last()
                            .is_some_and(|f| f.cell.is_some() && !f.cur_cell_text_seen) =>
                    {
                        if let Some(f) = tbls.last_mut() {
                            f.cur_cell_text_seen = true;
                            if let Some(c) = f.cell.as_mut() {
                                let mut attrs =
                                    c.attrs.take().map_or_else(Default::default, |a| *a);
                                for (value, name) in [
                                    (&mut attrs.text_direction, &b"textDirection"[..]),
                                    (&mut attrs.line_wrap, b"lineWrap"),
                                    (&mut attrs.vert_align, b"vertAlign"),
                                ] {
                                    if let Some(v) = attr_str(&e, name) {
                                        *value = v;
                                    }
                                }
                                c.attrs = attrs.boxed();
                            }
                        }
                        mark_not_simple(&mut paras);
                    }
                    b"tbl" => {
                        // Depth counter (#014): `tbls.len()` IS the current table-nesting depth.
                        // Reject before pushing the level that would exceed the cap.
                        limits::check_table_nesting(tbls.len())?;
                        mark_not_simple(&mut paras);
                        // 이 문단이 표를 품는다 = 표 앵커 후보(`</hp:p>` 에서 텍스트 유무로 확정).
                        if let Some(p) = paras.last_mut() {
                            p.hosts_table = true;
                        }
                        let rows = attr_usize(&e, b"rowCnt").unwrap_or(0);
                        let cols = attr_usize(&e, b"colCnt").unwrap_or(0);
                        let border_ref = attr_u64(&e, b"borderFillIDRef");
                        // noAdjust=1 → fixed row heights; 0/absent → auto-fit (content drives; don't floor).
                        let no_adjust = attr_usize(&e, b"noAdjust") == Some(1);
                        let split_over_tall_cells = attr_str(&e, b"pageBreak")
                            .as_deref()
                            .is_some_and(|value| value.eq_ignore_ascii_case("CELL"));
                        let repeat_first_row = attr_flag(&e, b"repeatHeader").unwrap_or(false);
                        let mut frame = TblFrame::new(
                            Table {
                                rows,
                                cols,
                                split_over_tall_cells,
                                repeat_first_row,
                                // Cells carry `<hp:tc header>` — the repeat needs a title cell in row 0.
                                title_cells_known: true,
                                provenance: hwpx_prov(),
                                ..Default::default()
                            },
                            pos_before,
                            border_ref,
                            no_adjust,
                        );
                        frame.text_wrap = attr_str(&e, b"textWrap").unwrap_or_default();
                        frame.z_order = attr_i32(&e, b"zOrder").unwrap_or(0);
                        frame.shapes_depth = shapes.len();
                        tbls.push(frame);
                    }
                    b"tc" => {
                        blocks.push(Vec::new());
                        if let Some(f) = tbls.last_mut() {
                            f.cell = Some(Cell::default());
                            f.cell_start = pos_before;
                            f.cell_para_depth = paras.len();
                            // Batch C: the cell's borderFill + its own-margin flag (its
                            // `<hp:cellMargin>` is the cell's OWN padding only when hasMargin="1").
                            f.cur_cell_border = attr_u64(&e, b"borderFillIDRef");
                            f.cur_cell_has_margin = attr_usize(&e, b"hasMargin") == Some(1);
                            // OWPML 제목 셀 — the rows `repeatHeader` repeats (`Table::repeats_first_row`).
                            if let Some(c) = f.cell.as_mut() {
                                c.header = attr_flag(&e, b"header").unwrap_or(false);
                                c.attrs = CellAttrs {
                                    name: attr_str(&e, b"name").unwrap_or_default(),
                                    protect: attr_flag(&e, b"protect").unwrap_or(false),
                                    editable: attr_flag(&e, b"editable").unwrap_or(false),
                                    ..Default::default()
                                }
                                .boxed();
                            }
                            f.cur_cell_text_seen = false;
                            f.cur_cell_sz = None;
                            f.cur_cell_margin = None;
                            f.cur_cell_last_vert = None;
                            f.cur_cell_page_segments = 0;
                        }
                    }
                    // D1: a `<hp:pic>` opens picture-capture mode (its `<hp:sz>` + `<hc:img>` fill a
                    // PicAccum; `</hp:pic>` builds the `Inline::Image`). Still a structural child →
                    // NOT re-emittable from the lossy AST, so the wrapping paragraph rides verbatim.
                    b"pic" => {
                        pic = Some(PicAccum::default());
                        mark_not_simple(&mut paras);
                    }
                    // 수식 — `<hp:pic>` 와 **완전히 같은 패턴**: 여는 태그가 누산기를 열고,
                    // 자식(`<hp:sz>`/`<hp:script>`)이 채우고, 닫는 태그가 `Inline::Equation` 을
                    // 만든다. 예전엔 `other =>` 폴백이 `mark_not_simple` 만 찍고 **내용을 통째로
                    // 버려서** 수식이 렌더/조판/export 어디에도 남지 않았다(스텁 박스조차 없음).
                    // 구조적 자식이므로 호스트 문단은 계속 non-simple = 재출력 시 바이트 그대로.
                    b"equation" => {
                        eq = Some(EqAccum::from_attrs(&e));
                        mark_not_simple(&mut paras);
                    }
                    // `<hp:script>` 는 수식 문맥에서만 텍스트 수집 대상이다(`in_t` 는 `<hp:t>` 전용).
                    b"script" if eq.is_some() => {
                        in_script = true;
                        mark_not_simple(&mut paras);
                    }
                    // 필드(하이퍼링크/누름틀/상호참조/메모) 시작 — `<hp:parameters>` 자식을 가지므로 Start.
                    // MEMO 만 내부 `<hp:subList>` 문단(풍선 본문)을 품는다. 프레임을 안 밀면 그
                    // 문단이 셀/본문 조판으로 새어 행 높이가 폭주한다(이슈 78: 11mm 셀이 74줄).
                    // HYPERLINK/FORMULA/CLICK_HERE 는 parameters 만 있고 보이는 글자는 호스트
                    // 문단의 fieldBegin~fieldEnd 사이라 프레임이 필요 없다.
                    b"fieldBegin" => {
                        let fa = FieldAccum::from_attrs(&e);
                        let isolate_memo = fa.field_type.eq_ignore_ascii_case("MEMO");
                        field = Some(fa);
                        mark_not_simple(&mut paras);
                        if isolate_memo {
                            blocks.push(Vec::new());
                            subs.push(SubFrame::FieldBody);
                        }
                    }
                    // 필드의 `Command` 파라미터(하이퍼링크 URL 등)만 본문 텍스트로 모은다.
                    b"stringParam" if field.is_some() => {
                        if attr_str(&e, b"name").as_deref() == Some("Command") {
                            in_field_cmd = true;
                        }
                        mark_not_simple(&mut paras);
                    }
                    // 머리말/꼬리말/각주/미주는 본문이 아니다 — `<hp:tc>` 와 **완전히 같은 패턴**으로
                    // blocks 프레임을 밀어 넣어 그 안의 `<hp:p>` 가 섹션 루트로 새는 것을 막는다.
                    // (프레임이 없으면 `</hp:p>` 가 머리말 문단을 본문 첫 줄에 일반 문단으로 조판했다.)
                    // 구조적 자식이므로 호스트 문단은 계속 non-simple = verbatim 재출력 대상이다.
                    b"header" | b"footer" => {
                        mark_not_simple(&mut paras);
                        blocks.push(Vec::new());
                        subs.push(SubFrame::Deco {
                            kind: if ln.as_ref() == b"header" {
                                DecoKind::Header
                            } else {
                                DecoKind::Footer
                            },
                            apply: apply_page(attr_str(&e, b"applyPageType").as_deref()),
                        });
                    }
                    b"footNote" | b"endNote" => {
                        mark_not_simple(&mut paras);
                        blocks.push(Vec::new());
                        subs.push(SubFrame::Note {
                            kind: if ln.as_ref() == b"footNote" {
                                NoteKind::Foot
                            } else {
                                NoteKind::End
                            },
                            number: attr_usize(&e, b"number").unwrap_or(0) as u16,
                            prefix_char: attr_wchar(&e, b"prefixChar"),
                            suffix_char: attr_wchar(&e, b"suffixChar"),
                            inst_id: attr_u64(&e, b"instId").unwrap_or(0) as u32,
                        });
                    }
                    b"hiddenComment" => {
                        mark_not_simple(&mut paras);
                        blocks.push(Vec::new());
                        subs.push(SubFrame::Hidden);
                    }
                    // 도형 글상자 / 표 캡션 — 메모 풍선과 같은 구멍. 한컴 lineseg 오라클의 **본문**
                    // 문단 스트림에 없고, 섹션 루트로 새면 짝이 밀린다(이슈 80).
                    // 셀 안의 drawText 는 rhwp 도 셀 문단으로 세므로 프레임을 밀면 셀 구조 불일치가
                    // 늘어난다 — 본문으로 새는 경우만 격리한다.
                    b"drawText" | b"caption" => {
                        mark_not_simple(&mut paras);
                        let in_cell = tbls.last().is_some_and(|f| f.cell.is_some());
                        if !in_cell {
                            blocks.push(Vec::new());
                            subs.push(SubFrame::Overlay);
                            // #543 — 표 자신의 캡션(그림 · 수식 · 도형의 캡션이 아님)은 버리지 않고 표가
                            // 가진다. 본문 흐름 격리는 그대로 — 문단은 `</hp:caption>` 에서 `Table.caption` 으로.
                            if ln.as_ref() == b"caption" && pic.is_none() && eq.is_none() {
                                if let Some(f) = tbls.last_mut().filter(|f| {
                                    f.caption.is_none()
                                        && f.table.caption.is_none()
                                        && f.shapes_depth == shapes.len()
                                }) {
                                    f.caption = Some(read_table_caption(&e));
                                }
                            }
                        }
                    }
                    // Structural children (secPr/ctrl/equation/container/…) make a paragraph NOT
                    // re-emittable from the lossy AST. `linesegarray`/`lineseg` are layout CACHE —
                    // safely dropped + recomputed by Hancom — so they don't break `simple`.
                    other => {
                        if matches!(other, b"pageNum" | b"newNum" | b"pageHiding") {
                            let at_start =
                                paras.len() == 1 && tbls.is_empty() && top_paragraphs_closed == 0;
                            read_page_number_control(
                                &e,
                                &mut numbering,
                                &mut paras,
                                !subs.is_empty(),
                                at_start,
                            );
                        } else if other == b"startNum" {
                            read_start_num(&mut numbering, &e);
                        }
                        if !matches!(other, b"linesegarray" | b"lineseg") {
                            mark_not_simple(&mut paras);
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) if pic.is_some() => {
                // D1: inside a `<hp:pic>`, capture the binary ref (`<hc:img binaryItemIDRef>`) and the
                // final display size (`<hp:sz width height>`). All pic children keep the paragraph
                // non-simple (verbatim re-emit) — never table geometry.
                match e.local_name().as_ref() {
                    b"img" => {
                        if let Some(p) = pic.as_mut() {
                            p.bin_ref = attr_str(&e, b"binaryItemIDRef");
                        }
                    }
                    b"sz" => {
                        if let Some(p) = pic.as_mut() {
                            if let Some(w) = attr_i32(&e, b"width") {
                                p.width = w;
                            }
                            if let Some(h) = attr_i32(&e, b"height") {
                                p.height = h;
                            }
                        }
                    }
                    _ => {}
                }
                mark_not_simple(&mut paras);
            }
            // Inside a `<hp:equation>`: only its `<hp:sz>` matters (the reserved box the typesetter
            // and the own-render stub use). Everything else (pos/outMargin/…) is structural.
            Ok(Event::Empty(e)) if eq.is_some() => {
                if let Some(a) = eq.as_mut() {
                    if e.local_name().as_ref() == b"sz" {
                        if let Some(w) = attr_i32(&e, b"width") {
                            a.width = w;
                        }
                        if let Some(h) = attr_i32(&e, b"height") {
                            a.height = h;
                        }
                    } else if e.local_name().as_ref() == b"pos" {
                        a.treat_as_char = attr_usize(&e, b"treatAsChar") != Some(0);
                    }
                }
                mark_not_simple(&mut paras);
            }
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                // 쪽 번호 위치 · 새 번호 · 현재 쪽 감추기(S2). 구조 자식이라 문단은 non-simple 로 남는다.
                b"pageNum" | b"newNum" | b"pageHiding" => {
                    let at_start =
                        paras.len() == 1 && tbls.is_empty() && top_paragraphs_closed == 0;
                    read_page_number_control(
                        &e,
                        &mut numbering,
                        &mut paras,
                        !subs.is_empty(),
                        at_start,
                    );
                    mark_not_simple(&mut paras);
                }
                b"startNum" => {
                    read_start_num(&mut numbering, &e);
                    mark_not_simple(&mut paras);
                }
                b"t" => {} // empty `<hp:t/>` — keeps an empty run; not a simple-breaker
                b"cellAddr" => {
                    if let Some(c) = tbls.last_mut().and_then(|f| f.cell.as_mut()) {
                        c.col = attr_usize(&e, b"colAddr").unwrap_or(0);
                        c.row = attr_usize(&e, b"rowAddr").unwrap_or(0);
                    }
                }
                b"cellSpan" => {
                    if let Some(c) = tbls.last_mut().and_then(|f| f.cell.as_mut()) {
                        c.col_span = attr_usize(&e, b"colSpan").unwrap_or(1).max(1);
                        c.row_span = attr_usize(&e, b"rowSpan").unwrap_or(1).max(1);
                    }
                }
                // Batch C: the cell's laid-out size → its column-width/row-height contribution.
                b"cellSz" => {
                    if let Some(f) = tbls.last_mut() {
                        f.cur_cell_sz = Some((
                            attr_i32(&e, b"width").unwrap_or(0),
                            attr_i32(&e, b"height").unwrap_or(0),
                        ));
                    }
                }
                // Batch C: the cell's inner padding (applied at `</hp:tc>` only when hasMargin="1").
                b"cellMargin" => {
                    if let Some(f) = tbls.last_mut() {
                        f.cur_cell_margin = Some([
                            attr_i32(&e, b"left").unwrap_or(0),
                            attr_i32(&e, b"right").unwrap_or(0),
                            attr_i32(&e, b"top").unwrap_or(0),
                            attr_i32(&e, b"bottom").unwrap_or(0),
                        ]);
                    }
                }
                // 표 바깥 여백(`<hp:outMargin>`) — 조판이 표 위/아래로 예약하는 세로 공간이다.
                // 예전엔 `other` 폴백으로 버려져 `outer_margin_*` 이 전부 0 이었다(benchmark1.hwpx 는
                // 표 74개 전부 top/bottom=283 ⇒ 표당 566 HWPUNIT 세로 누락). `<hp:inMargin>` 과 같은
                // 위치 규칙: 첫 `<hp:tr>` 앞에 오므로 `f.cell` 이 None 일 때만 표의 값으로 읽는다
                // (도형/그림의 outMargin 은 위쪽 `pic` 분기 또는 셀 컨텍스트에서 걸러진다).
                //
                // ⚠️ 상쇄 주의 — 이 수정은 아래 `is_table_anchor`(표 앵커 문단의 빈 줄 초과 예약)와
                // **한 몸이다**. 둘 다 세로 회계 오차인데 부호가 반대라 오래 서로를 가리고 있었다:
                // 앵커 빈 줄이 표당 ~1300 HWPUNIT 을 과다 예약하고, 이 바깥여백 누락이 표당 566 을
                // 과소 예약했다. 실측(benchmark1.hwpx, ApproxFontMetrics · 행높이 바닥 고정 기준):
                //   원래(둘 다 버그)      : 20쪽 / 368줄
                //   앵커만 고침(이것 없이): 19쪽 / 301줄  ← 쪽수가 되레 깨진다
                //   둘 다 고침            : 20쪽 / 301줄  ← rhwp lift 와 완전 일치
                // 한쪽만 되돌리지 마라. 회귀 잠금은 `hwp-core/tests/hwpx_rhwp_parity.rs`.
                b"outMargin" => {
                    if let Some(f) = tbls.last_mut() {
                        if f.cell.is_none() {
                            f.table.outer_margin_left = attr_i32(&e, b"left").unwrap_or(0);
                            f.table.outer_margin_right = attr_i32(&e, b"right").unwrap_or(0);
                            f.table.outer_margin_top = attr_i32(&e, b"top").unwrap_or(0);
                            f.table.outer_margin_bottom = attr_i32(&e, b"bottom").unwrap_or(0);
                        }
                    }
                }
                // 표 자신의 `<hp:sz>`(첫 행 앞 · `<hp:pos>` 앞) — 「크기 고정」이면 행이 내용만큼 자라지 않는다.
                b"sz" => {
                    if let Some(f) = tbls.last_mut().filter(|f| f.cell.is_none() && !f.pos_seen) {
                        f.table.size_locked = attr_flag(&e, b"protect").unwrap_or(false);
                        f.object_height = attr_i32(&e, b"height").unwrap_or(0);
                    }
                    mark_not_simple(&mut paras);
                }
                // #544 — 표 자신의 `<hp:pos>`(첫 행 앞의 첫 것). 글 앞 · 글 뒤로 띄운 표면 그 배치를
                // `float_placement` 로 읽는다 — .hwp 리프트(`lift_table_float`)와 같은 조건 · 같은 필드라
                // 조판(흐름을 쓰지 않음)과 내보내기(떠 있는 `<hp:pos>` 를 그대로 다시 씀)가 함께 읽는다.
                // 오프셋은 도형과 같은 `attr_offset`(부호 없는 32비트로 쓴 음수, #572).
                b"pos" => {
                    if let Some(f) = tbls.last_mut().filter(|f| f.cell.is_none() && !f.pos_seen) {
                        f.pos_seen = true;
                        f.inline = attr_usize(&e, b"treatAsChar") == Some(1);
                        let floats = attr_usize(&e, b"treatAsChar") == Some(0)
                            && matches!(f.text_wrap.as_str(), "IN_FRONT_OF_TEXT" | "BEHIND_TEXT");
                        if floats {
                            let token = |name: &[u8]| attr_str(&e, name).unwrap_or_default();
                            f.table.float_placement = Some(TableFloat {
                                text_wrap: f.text_wrap.clone(),
                                vert_rel_to: token(b"vertRelTo"),
                                horz_rel_to: token(b"horzRelTo"),
                                vert_align: token(b"vertAlign"),
                                horz_align: token(b"horzAlign"),
                                vert_offset: attr_offset(&e, b"vertOffset"),
                                horz_offset: attr_offset(&e, b"horzOffset"),
                                z_order: f.z_order,
                            });
                            // 리프트와 같다 — 통째로 다시 쓸 때 `treatAsChar="0"` 으로 남는다.
                            f.table.treat_as_char = Some(false);
                        } else if attr_usize(&e, b"treatAsChar") == Some(0)
                            && f.text_wrap == "TOP_AND_BOTTOM"
                            && attr_str(&e, b"vertRelTo").as_deref() == Some("PARA")
                        {
                            f.table.para_anchor_vert_offset = Some(attr_offset(&e, b"vertOffset"));
                        }
                    }
                    mark_not_simple(&mut paras);
                }
                // Batch C: the table-DEFAULT cell padding (`<hp:inMargin>` sits before the first row,
                // so `f.cell` is None then; a picture's inMargin is handled by the pic arm above).
                b"inMargin" => {
                    if let Some(f) = tbls.last_mut() {
                        if f.cell.is_none() {
                            f.table.padding = Some([
                                attr_i32(&e, b"left").unwrap_or(0),
                                attr_i32(&e, b"right").unwrap_or(0),
                                attr_i32(&e, b"top").unwrap_or(0),
                                attr_i32(&e, b"bottom").unwrap_or(0),
                            ]);
                        }
                    }
                }
                // Inline whitespace/control chars carried INSIDE a run — emit them as TEXT so the
                // line-breaker sees the same break opportunities Hancom does. `<hp:fwSpace/>` (전각
                // 공백) is the load-bearing one: dropping it glued "라벨(Problem)" and forced a mid-word
                // Latin break; as U+3000 the breaker wraps at the space. These are pure inline text, so
                // (unlike the `other` arm) they do NOT mark the paragraph non-simple.
                b"fwSpace" => push_inline_char(&mut paras, '\u{3000}'),
                b"nbSpace" => push_inline_char(&mut paras, '\u{00A0}'),
                b"tab" => push_inline_char(&mut paras, '\t'),
                b"lineBreak" => push_inline_char(&mut paras, '\n'),
                b"lineseg" => {
                    if let Some(p) = paras.last_mut() {
                        p.stored_lines.push(StoredLine {
                            text_pos: attr_u64(&e, b"textpos")
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(0),
                            horz_pos: attr_i32(&e, b"horzpos").unwrap_or(0),
                            horz_size: attr_i32(&e, b"horzsize").unwrap_or(0),
                            vertical_pos: attr_i32(&e, b"vertpos").unwrap_or(0),
                            vertical_size: attr_i32(&e, b"vertsize").unwrap_or(0),
                            spacing: attr_i32(&e, b"spacing").unwrap_or(0),
                        });
                    }
                    // #643 — 표 밖 문단의 첫 저장 줄 간격(표 호스트 줄이면 한컴이 표 뒤에 남기는 간격).
                    if tbls.is_empty() {
                        if let Some(p) = paras.last_mut() {
                            if p.first_line_spacing.is_none() {
                                p.first_line_spacing = Some(attr_i32(&e, b"spacing").unwrap_or(0));
                            }
                        }
                    }
                    if let Some(frame) = tbls.last_mut().filter(|frame| frame.cell.is_some()) {
                        if let Some(vert) = attr_i32(&e, b"vertpos") {
                            if frame.cur_cell_last_vert.is_none() {
                                frame.cur_cell_page_segments = 1;
                            } else if frame.cur_cell_last_vert.is_some_and(|last| vert < last) {
                                frame.cur_cell_page_segments += 1;
                            }
                            frame.lines_start_over |=
                                frame.cur_cell_last_vert.is_some_and(|last| vert <= last);
                            frame.cur_cell_last_vert = Some(vert);
                        }
                    }
                }
                // 필드 끝 마커 — 항상 self-closing. 짝(`beginIDRef`)을 그대로 들고 간다.
                b"fieldEnd" => {
                    let id = attr_u64(&e, b"beginIDRef").unwrap_or(0) as u32;
                    push_pending(&mut paras, Inline::FieldEnd(id));
                    mark_not_simple(&mut paras);
                }
                // 파라미터 없는 필드 시작(`<hp:fieldBegin …/>`)도 실물에 존재한다 — Start 경로와
                // 같은 누산기를 즉시 확정한다.
                b"fieldBegin" => {
                    let fa = FieldAccum::from_attrs(&e);
                    push_pending(&mut paras, Inline::FieldBegin(fa.into_marker()));
                    mark_not_simple(&mut paras);
                }
                // 자기 닫힘 런 `<hp:run charPrIDRef="40"/>` — 글자도 개체도 없는 **빈 런**이다(한컴이 빈 간격 문단에 쓴다).
                // 예전엔 아래 `other` 폴백이 구조 자식으로 보아 문단을 non-simple 로 만들었고, 그 빈 줄이 `own_hit_test` 에서
                // `editable:false` 라 눌러도 캐럿이 서지 않았다(#506). 구조가 아니니 simple 을 깨지 않는다.
                // 글이 있는 문단에서는 런을 만들지 않는다(런 순번이 그대로다). 다만 문단이 끝날 때까지 다른 런이 없으면
                // (빈 문단) 이 런 하나를 빈 런으로 남긴다 — 한글은 빈 줄의 높이를 그 런의 글자 크기로 잡는다(#536,
                // 공개 코퍼스 저장 lineseg 1,364/1,364). 열고 닫는 꼴과 `.hwp` lift(이슈 074)가 이미 그렇다.
                b"run" => {
                    if let Some(p) = paras.last_mut() {
                        if p.empty_run.is_none() {
                            p.empty_run = Some(attr_str(&e, b"charPrIDRef"));
                        }
                    }
                }
                // `<hp:lineseg/>` (inside linesegarray) is layout cache; everything else structural.
                other => {
                    if !matches!(other, b"lineseg" | b"linesegarray") {
                        mark_not_simple(&mut paras);
                    }
                }
            },
            // 수식 스크립트 본문. `<hp:t>` 전용인 `in_t` 와 분리해야 한다 — 예전엔 `in_t` 만 있어
            // 스크립트 텍스트가 어디에도 잡히지 않았다.
            Ok(Event::Text(e)) if in_script => {
                if let Some(a) = eq.as_mut() {
                    a.script.push_str(&e.unescape().unwrap_or_default());
                }
            }
            // 한컴/변환기에 따라 스크립트를 CDATA 로 쓰기도 한다(수식엔 `<`, `&` 가 흔하다).
            Ok(Event::CData(e)) if in_script => {
                if let Some(a) = eq.as_mut() {
                    a.script.push_str(&String::from_utf8_lossy(&e.into_inner()));
                }
            }
            Ok(Event::Text(e)) if in_field_cmd => {
                if let Some(f) = field.as_mut() {
                    f.command.push_str(&e.unescape().unwrap_or_default());
                }
            }
            Ok(Event::Text(e)) if in_t => {
                if let Some((_, t)) = paras.last_mut().and_then(|p| p.cur_run.as_mut()) {
                    t.push_str(&e.unescape().unwrap_or_default());
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"t" => in_t = false,
                b"script" => in_script = false,
                b"stringParam" => in_field_cmd = false,
                // 수식 확정 → 현재 열린 런의 `Inline::Equation`. 파생 캐시 `rendered_svg` 는
                // rhwp 의존(그리고 wasm 비대상)이라 여기선 항상 `None` — 렌더러가 스텁 박스로
                // 폴백하므로 순수 가산이다(.hwp lift 의 렌더 실패 경로와 같은 상태).
                b"equation" => {
                    if let Some(a) = eq.take() {
                        push_pending(&mut paras, Inline::Equation(a.into_ref()));
                    }
                }
                b"fieldBegin" => {
                    if let Some(f) = field.take() {
                        if matches!(subs.last(), Some(SubFrame::FieldBody)) {
                            let _ = subs.pop();
                            // 메모 풍선 본문. 호스트 문단은 non-simple 이라 원문 XML 이 왕복한다.
                            let _body = blocks.pop();
                        }
                        push_pending(&mut paras, Inline::FieldBegin(f.into_marker()));
                    }
                }
                b"run" => {
                    if let Some(p) = paras.last_mut() {
                        let end = reader.buffer_position() as usize; // just past `</hp:run>`
                        flush_run(p, Some(end));
                    }
                }
                b"p" => {
                    if let Some(mut p) = paras.pop() {
                        flush_run(&mut p, None);
                        keep_lone_empty_run(&mut p);
                        let end = reader.buffer_position() as usize; // just past `</hp:p>`
                                                                     // Top-level iff no enclosing paragraph remains.
                        let top_level = paras.is_empty();
                        if top_level {
                            top_paragraphs_closed += 1;
                        }
                        let source = top_level.then(|| {
                            let text_zone = compute_text_zone(&p);
                            ParaSource {
                                span: (p.start, end),
                                para_pr: p.para_pr.clone(),
                                style: p.style.clone(),
                                id: p.id.clone(),
                                simple: p.simple,
                                elements: elements_around_text(&p, text_zone),
                                text_zone,
                                shape_edit_runs: None,
                                elements_edited: false,
                            }
                        });
                        // 표 호스트 문단 = 표를 품고 보이는 텍스트가 없는 문단. 한컴은 여기에 줄을
                        // 하나도 걸지 않는다(표가 그 자리를 차지한다) — 조판이 이 플래그를 보고
                        // 줄 예약을 건너뛴다(`hwp-typeset` place.rs/lib.rs). 플래그가 없던 동안은
                        // 표마다 빈 줄 1개가 초과 예약됐다(benchmark1.hwpx 실측 +67줄 = 표 개수).
                        // .hwp lift 의 `is_table_anchor` 와 같은 판정식.
                        //
                        // ⚠️ 위 `<hp:outMargin>` 파싱과 **한 몸**이다(부호 반대의 상쇄 오차) — 자세한
                        // 실측 수치는 그쪽 주석 참조. 한쪽만 되돌리면 쪽수가 깨진다.
                        //
                        // 블록 순서는 그대로 둔다: 우리는 `[Table, 호스트문단]`(`</hp:tbl>` 이 먼저
                        // 닫힌다), lift 는 `[앵커문단, Table]`. 앵커는 어차피 줄을 예약하지 않으므로
                        // 조판 결과는 같고, 순서를 바꾸면 직렬화의 `src_span` 오름차순 가정과 바이트
                        // 보존 왕복에 닿는다 — 이득 없이 해자만 흔드는 변경이라 하지 않는다.
                        let text_empty = !p.runs.iter().any(|r| {
                            r.content
                                .iter()
                                .any(|i| matches!(i, Inline::Text(s) if !s.trim().is_empty()))
                        });
                        // #645 — keep Hangul's stored lines only for a plain-text table-cell paragraph:
                        // no control · object (`simple`) and no tab, so `textpos` counts characters. Every other paragraph lays out live.
                        let in_cell = tbls.last().is_some_and(|f| f.cell.is_some());
                        let stored_lines = if in_cell && p.simple && !p.has_tab && !p.hosts_table {
                            std::mem::take(&mut p.stored_lines)
                        } else {
                            Vec::new()
                        };
                        // #643 — 본문의 빈 표 호스트 문단이 표를 제 줄에 싣고(글자처럼 취급) 한컴이 그 줄의 간격을 저장했으면,
                        // 그 간격을 표 뒤 간격으로 싣는다(`Table::source_anchor_spacing_after` — .hwp 가 저장 줄 증거로 싣는
                        // 같은 칸이라 조판 세 걸음이 이미 표 뒤에 더한다). 한컴은 본문 표 호스트 줄 다음 블록을
                        // `vertpos + vertsize + spacing` 에 놓는다 — 이 간격이 빠지면 표마다(16pt · 160% 면 9.6pt) 줄이 위로 쌓였다.
                        // 위아래 배치 표의 호스트 줄은 표 옆에 걸려 다음 블록이 표 바로 밑에서 시작하므로 싣지 않고, 저장 줄이
                        // 없는 파일(변환 · 합성)은 그대로 0 이다.
                        if top_level && p.hosts_table && text_empty && p.host_inline == Some(true) {
                            // #647 — 음수 간격(비율 100 % 아래 호스트 줄)도 싣는다: 한컴은 그것도 적용한다.
                            let spacing = p.first_line_spacing.filter(|s| *s != 0);
                            if let Some(Block::Table(t)) =
                                blocks.last_mut().and_then(|b| b.last_mut())
                            {
                                // #647 — 저장 줄이 있었는지도 남긴다: 없으면 조판이 문단 모양으로 간격을 셈한다.
                                t.host_line_stored = p.first_line_spacing.is_some();
                                if let Some(spacing) = spacing {
                                    if t.source_anchor_spacing_after == 0 {
                                        t.source_anchor_spacing_after = spacing;
                                    }
                                }
                            }
                        }
                        // 글도 품은 표 호스트 문단 — 표가 글과 다른 줄이면 그 차례와 표 줄의 간격을 표에 적는다.
                        let table_on_last_line = p.hosts_table
                            && !text_empty
                            && blocks
                                .last_mut()
                                .is_some_and(|target| settle_text_host_tables(&p, target));
                        if let Some(target) = blocks.last_mut() {
                            target.push(Block::Paragraph(Paragraph {
                                stored_lines,
                                is_table_anchor: p.hosts_table && text_empty,
                                table_on_last_line,
                                // `<hp:p pageBreak="1">` = 쪽 나누기 앞에서(이슈 080). 표 호스트
                                // 앵커에도 그대로 싣는다 — 우리 블록 순서는 `[Table, 앵커]` 라
                                // 앵커에서 그대로 실행하면 break 가 표 **뒤**에 걸린다. 그 보정은
                                // 조판 3경로가 공유하는 `hwp_typeset::section_page_breaks` 한 곳에서
                                // 한다(순서/직렬화 해자를 건드리지 않는 유일한 자리).
                                page_break_before: p.page_break,
                                page_number_marks: p.page_number_marks,
                                runs: p.runs,
                                // Capture paraPrIDRef for EVERY paragraph — not just top-level
                                // `source` — so nested cell paragraphs' align/indent/line-spacing
                                // resolve in the pool pass too.
                                para_ref: p.para_pr.clone(),
                                source,
                                cell_source: p.cell.filter(|_| in_cell).map(|c| CellParaSource {
                                    span: (p.start, end),
                                    nested: c.nested,
                                    elements: c.elements,
                                }),
                                provenance: hwpx_prov(),
                                ..Default::default()
                            }));
                        }
                    }
                }
                b"pic" => {
                    // D1: finish the picture → an `Inline::Image` on the current open run (its bytes
                    // are resolved from the package's BinData in a later pass). A pic without a binary
                    // ref (external/broken) is dropped.
                    if let Some(pa) = pic.take() {
                        if let Some(bin_ref) = pa.bin_ref.filter(|r| !r.is_empty()) {
                            push_pending(
                                &mut paras,
                                Inline::Image(ImageRef {
                                    bin_ref,
                                    width: pa.width,
                                    height: pa.height,
                                    ..Default::default()
                                }),
                            );
                        }
                    }
                }
                // 머리말/꼬리말/각주 프레임을 닫는다 — 본문(blocks[0])이 아니라 각자의 IR 자리로.
                // 머리말/꼬리말 → `Section.decorations`, 각주/미주 → 호스트 문단 런의 `Inline::Note`
                // (.hwp lift 와 같은 구조). 여는 태그를 못 본 채 닫는 태그만 온 깨진 XML 이면
                // `subs.pop()` 이 None 이라 blocks 스택은 건드리지 않는다(루트 프레임 보호).
                b"header" | b"footer" | b"footNote" | b"endNote" => {
                    if let Some(fr) = subs.pop() {
                        let body = blocks.pop().unwrap_or_default();
                        match fr {
                            SubFrame::Deco { kind, apply } => decos.push(PageDecoration {
                                kind,
                                apply,
                                blocks: body,
                                // 이 머리말/꼬리말은 섹션 XML 안에 그대로 있고 직렬화가 그 바이트를
                                // 통째로 재출력한다 — 다시 합성해 끼워 넣으면 **중복**된다.
                                from_source: true,
                            }),
                            SubFrame::Note {
                                kind,
                                number,
                                prefix_char,
                                suffix_char,
                                inst_id,
                            } => {
                                if !paras.is_empty() {
                                    push_pending(
                                        &mut paras,
                                        Inline::Note(NoteRef {
                                            kind,
                                            number,
                                            prefix_char,
                                            suffix_char,
                                            inst_id,
                                            body,
                                        }),
                                    );
                                } else if let Some(target) = blocks.last_mut() {
                                    // OWPML 은 각주를 항상 문단 안에 넣으므로 도달 불가.
                                    // 그래도 콘텐츠를 버리지는 않는다(현행 동작과 동일한 자리로).
                                    target.extend(body);
                                }
                            }
                            SubFrame::FieldBody | SubFrame::Overlay | SubFrame::Hidden => {
                                // `</hp:fieldBegin>` / `</hp:drawText>` 가 정상 닫힘. 여기로 오면
                                // 태그 짝이 틀린 XML — 프레임만 버린다.
                            }
                        }
                    }
                }
                b"hiddenComment" => {
                    if matches!(subs.last(), Some(SubFrame::Hidden)) {
                        let _ = subs.pop();
                        let _hidden = blocks.pop();
                    }
                }
                // 도형 글상자 / 표 캡션 프레임을 닫는다. 본문·셀로 보내지 않는다(호스트는
                // non-simple 이라 원문 XML 이 왕복). 여는 태그 없이 닫히면 루트 프레임을 지킨다.
                b"drawText" | b"caption" => {
                    if matches!(subs.last(), Some(SubFrame::Overlay)) {
                        let _ = subs.pop();
                        let body = blocks.pop().unwrap_or_default();
                        // #542: 글상자 본문은 버리지 않고 그 도형이 가진다 — 본문 흐름에는 여전히 넣지 않는다.
                        if e.local_name().as_ref() == b"drawText" {
                            take_text_box_body(&mut shapes, body);
                        } else if let Some(f) = tbls.last_mut().filter(|f| {
                            // 여는 길과 같은 가드: 표 캡션 안 그림 · 수식 · 도형의 캡션이 먼저 닫혀도 표의
                            // 캡션 자리를 가져가지 않는다(가져가면 진짜 캡션 글이 버려진다).
                            pic.is_none()
                                && eq.is_none()
                                && f.caption.is_some()
                                && f.shapes_depth == shapes.len()
                        }) {
                            // #543 — 표 자신의 캡션 문단.
                            let mut caption = f.caption.take().expect("checked");
                            caption.blocks = body;
                            f.table.caption = Some(caption);
                        }
                    }
                }
                b"tc" => {
                    let cell_blocks = blocks.pop().unwrap_or_default();
                    if let Some(f) = tbls.last_mut() {
                        if let Some(mut c) = f.cell.take() {
                            c.blocks = cell_blocks;
                            c.active = true;
                            // `[<hp:tc … </hp:tc>)` span for surgical in-place cell re-emit (057).
                            c.src_span = Some((f.cell_start, reader.buffer_position() as usize));
                            // Batch C: resolve the cell's borderFill → per-edge borders / shade /
                            // diagonal (the SAME fields the .hwp lift fills, so the shared renderer
                            // draws the cell identically). Own padding only when hasMargin="1".
                            if let Some(bf) = f.cur_cell_border.and_then(|id| borders.get(&id)) {
                                c.borders = bf.borders;
                                c.shade_color = bf.shade;
                                c.has_border = bf.has_border;
                                c.diagonal = bf.diagonal;
                                c.fill_image = bf.image.as_ref().map(|(bin_ref, brush)| ImageRef {
                                    bin_ref: bin_ref.clone(),
                                    source_xml: Some(brush.clone()),
                                    ..Default::default()
                                });
                            }
                            if f.cur_cell_has_margin {
                                c.padding = f.cur_cell_margin;
                            }
                            let (w, h) = f.cur_cell_sz.unwrap_or((0, 0));
                            // 이슈 074: 저장된 셀 실폭을 셀에 붙인다 — 열 격자(col_widths)는 행마다
                            // 열 경계가 다른 한글 표에서 최대 2배까지 틀리고, 그만큼 셀 글이 더
                            // 줄바꿈돼 행 높이가 부푼다.
                            c.width = (w > 0).then_some(w);
                            c.source_page_segments = f.cur_cell_page_segments;
                            f.geoms.push(CellGeom {
                                row: c.row,
                                col: c.col,
                                row_span: c.row_span.max(1),
                                col_span: c.col_span.max(1),
                                width: w,
                                height: h,
                            });
                            f.table.cells.push(c);
                        }
                        f.cur_cell_border = None;
                        f.cur_cell_sz = None;
                        f.cur_cell_has_margin = false;
                        f.cur_cell_margin = None;
                        f.cur_cell_last_vert = None;
                        f.cur_cell_page_segments = 0;
                    }
                }
                b"tbl" => {
                    if let Some(mut f) = tbls.pop() {
                        // Batch C: real column widths + row-height floors from the captured cell
                        // geometry (equal-split was the wrong-proportion + mis-pagination culprit).
                        if f.table.cols > 0 {
                            f.table.col_widths = derive_col_widths_hwpx(&f.geoms, f.table.cols);
                        }
                        // Row-height handling splits on `noAdjust`:
                        //  • FIXED (noAdjust=1): apply the stored `<hp:cellSz height>` as the `row_heights`
                        //    floor (the codec round-trips it — issue 054/020).
                        //  • AUTO-FIT (noAdjust=0, the common case): keep `row_heights` CONTENT-DRIVEN (so
                        //    the round-trip codec is untouched) but RETAIN the stored floor in
                        //    `stored_row_heights` — a RENDER-IR field the app uses to offer two faithful
                        //    readings of a lossy conversion: FAITHFUL (floor to these = mirror Hancom's 20p,
                        //    checklist 1–7/page) vs 레이아웃 정리 (content-fit = the .hwp look, 1–12/page).
                        //    Both are toggled in the wasm layer; neither reaches saved bytes (src_span).
                        if f.table.rows > 0 {
                            let stored = stored_row_heights_hwpx(&f.geoms, f.table.rows);
                            if f.no_adjust {
                                f.table.row_heights = stored;
                                // #613: `<hp:tbl noAdjust="1">` 플래그는 왕복 직렬화(`noAdjust="1"`)와
                                // 사용자 행 높이 편집(`geometry_edited`) 보존을 위해 유지한다. 조판은
                                // 한컴 PDF 실측(18쌍 · 798칸)에 따라 저장 줄 범위가 없는 HWPX
                                // `noAdjust="1"` 행의 선언 높이를 바닥값으로 써서 넘치는 내용을 자르지 않는다.
                                f.table.fixed_row_heights = true;
                            } else {
                                f.table.stored_row_heights = stored;
                            }
                        }
                        let row = f.geoms.iter().map(|g| g.height).max().unwrap_or(0);
                        if f.table.rows == 1
                            && f.pos_seen
                            && !f.inline
                            && (1..row).contains(&f.object_height)
                            && !f.lines_start_over
                        {
                            f.table.page_foot_height = Some(f.object_height);
                        }
                        // The table's OWN outline borderFill (표 외곽 테두리).
                        if let Some(bf) = f.border_ref.and_then(|id| borders.get(&id)) {
                            f.table.borders = bf.borders;
                        }
                        // BORDER RECOVERY (lossy-conversion heuristic, HWPX-only): when EVERY active
                        // cell is borderless — the all-NONE-borderFill fingerprint a lossy hwp→hwpx
                        // converter leaves behind — synthesize 한글's default thin grid so the table
                        // renders like its .hwp/PDF twin. Nested tables close first, so a 자가진단표's
                        // inner grid is recovered before its 1×1 wrapper (which the ≥2-cell floor skips).
                        // RENDER IR only: the original NONE borderFillIDRef re-serializes verbatim via
                        // `src_span` (round-trip moat) — no fabricated border is ever saved.
                        if table_is_border_stripped(&f.table.cells) {
                            recover_stripped_borders(&mut f.table.cells);
                        }
                        // Record EVERY table's `[<hp:tbl … </hp:tbl>)` span — TOP-LEVEL and NESTED.
                        // Top-level: re-emit a dirty table at its original anchor instead of the
                        // section end (issue 057). Nested: a 1×1 frame wrapper's INNER table needs
                        // its own span too, because a table edit op marks only the inner table/cell
                        // dirty (never the outer wrapper) — so the serializer splices the inner
                        // table's dirty `<hp:tc>` spans in place and leaves the wrapper verbatim
                        // (issue 060). Nested spans index the SAME section XML buffer as top-level
                        // ones. Export provenance only — render/equality ignore it.
                        f.table.src_span = Some((f.start, reader.buffer_position() as usize));
                        // #643 — a table outside any other table: tell its host paragraph whether it sits in the
                        // host's line (the host's stored line spacing then follows the table).
                        if tbls.is_empty() {
                            let top_level = paras.len() == 1;
                            if let Some(p) = paras.last_mut() {
                                let inline = f.inline && f.table.float_placement.is_none();
                                // #647 — 같은 문단의 앞 표도 그 줄에 실렸으면 이 표는 그 줄을 함께 쓴다(한컴은 나란히 놓는다).
                                f.table.shares_host_line =
                                    top_level && inline && p.host_inline == Some(true);
                                f.table.in_host_line = top_level && inline;
                                p.host_inline = Some(inline);
                                // #647 — 앞 표와 이 표 사이의 글(대개 빈칸)은 한컴이 그 줄에 글자로 놓는다: 나란히 놓을 때 그 폭만큼 띈다.
                                let text = para_text_so_far(p);
                                if f.table.shares_host_line {
                                    let lead: String =
                                        text.chars().skip(p.host_text_mark).collect();
                                    // 두 표 사이 강제 줄바꿈(`<hp:lineBreak/>`)이면 뒤 표는 다음 줄 — 나란히 놓지 않는다.
                                    if lead.contains('\n') {
                                        f.table.shares_host_line = false;
                                    } else {
                                        f.table.host_line_lead = lead;
                                    }
                                }
                                p.host_text_mark = text.chars().count();
                            }
                        }
                        // 표 앞에 보이는 글이 있는 글자처럼 취급 표 — 글 아래 줄인지는 문단이 닫힐 때 정한다.
                        f.table.below_host_text = f.inline
                            && f.table.float_placement.is_none()
                            && paras
                                .last()
                                .is_some_and(|p| !para_text_so_far(p).trim().is_empty());
                        if let Some(top) = blocks.last_mut() {
                            top.push(Block::Table(f.table));
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        if ends_element {
            close_cell_element(reader.buffer_position() as usize, depth, &mut paras);
        }
    }

    if let Some(root) = blocks.first_mut() {
        out.append(root);
    }
    Ok(numbering)
}

/// 쪽 번호 제어 하나를 읽어 지금 열린(가장 안쪽) 문단에 표지로 단다. 본문이 아닌 프레임(머리말 ·
/// 꼬리말 · 각주 · 메모 · 글상자) 안이면 그 구역의 쪽 번호를 끈다.
fn read_page_number_control(
    e: &BytesStart,
    numbering: &mut PageNumberFacts,
    paras: &mut [ParaAccum],
    in_sub_frame: bool,
    at_section_start: bool,
) {
    let local = e.local_name();
    let name = local.as_ref();
    if !matches!(name, b"pageNum" | b"newNum" | b"pageHiding") {
        return;
    }
    if in_sub_frame {
        numbering.turn_off(PageNumberOff::OutsideBody);
        return;
    }
    let mark = match name {
        b"pageNum" => read_page_num(numbering, e),
        b"newNum" => {
            let mark = read_new_num(numbering, e);
            if mark.is_some() && at_section_start {
                numbering.restart_at_start = true;
            }
            mark
        }
        _ => matches!(attr_str(e, b"hidePageNum").as_deref(), Some("1" | "true"))
            .then_some(PageNumberMark::Hide),
    };
    if let Some(mark) = mark {
        match paras.last_mut() {
            Some(paragraph) => paragraph.page_number_marks.push(mark),
            None => numbering.turn_off(PageNumberOff::OutsideBody),
        }
    }
}

/// Push the open run (if any) into the paragraph's run list — empty-text runs are KEPT (dropping
/// them would shift run indices and misaddress per-run edits). Any `<hp:pic>`s parsed inside the run
/// (D1) ride along as `Inline::Image` after the text.
/// Append an inline control character to the paragraph's OPEN run. Used for `<hp:fwSpace/>` (전각 공백,
/// U+3000), `<hp:nbSpace/>` (묶음 빈칸, NBSP), `<hp:tab/>` and `<hp:lineBreak/>` — self-closing elements
/// that carry TEXT content, not structure. Dropping them (the old `other` arm did) glued neighbours
/// together and, worse, removed the LINE-BREAK OPPORTUNITY a full-width space provides: a label
/// "1. 문제인식<fwSpace>(Problem)" wrapped mid-word ("(Proble"/"m)") instead of at the space like Hancom.
/// A no-op when no run is open (a stray control char outside `<hp:run>`), which OWPML does not produce.
fn push_inline_char(paras: &mut [ParaAccum], ch: char) {
    if let Some(p) = paras.last_mut() {
        p.has_tab |= ch == '\t';
        if let Some((_, t)) = p.cur_run.as_mut() {
            t.push(ch);
        }
    }
}

/// Close the open run. `end` = byte offset just past `</hp:run>` when the run closed normally
/// (`None` when it is flushed from somewhere else, e.g. `</hp:p>` — then it has no addressable
/// span and the paragraph falls out of the W4.2 text-zone lane).
fn flush_run(p: &mut ParaAccum, end: Option<usize>) {
    // 그림/각주/수식/필드 마커는 런 끝에 붙인다 — .hwp lift 와 같은 v1 근사(정확한 런 중간
    // 앵커는 후속). 서로의 상대 순서는 문서 순서 그대로 보존된다(단일 `pending` 리스트).
    let pending = std::mem::take(&mut p.pending);
    let structural = std::mem::take(&mut p.cur_run_structural) || !pending.is_empty();
    if let Some((char_ref, text)) = p.cur_run.take() {
        let mut content: Vec<Inline> = vec![Inline::Text(text)];
        content.extend(pending);
        p.runs.push(Run {
            char_shape: 0,
            char_ref,
            content,
        });
        p.run_meta.push(RunMeta {
            span: end.map(|e| (p.cur_run_start, e)),
            structural,
        });
    } else if !pending.is_empty() {
        // 명시적 `<hp:run>` 바깥의 그림/각주/수식 — 자체 런으로 내보내 살려 둔다.
        p.runs.push(Run {
            char_shape: 0,
            char_ref: None,
            content: pending,
        });
        p.run_meta.push(RunMeta {
            span: None,
            structural: true,
        });
    }
}

/// A paragraph that closed with no run at all but held a self-closing `<hp:run charPrIDRef="N"/>` keeps
/// that run as ONE empty run — the same IR as the paired form `<hp:run charPrIDRef="N"></hp:run>` and as
/// the `.hwp` lift of a blank paragraph (이슈 074). Without it the blank line has no char shape and is
/// typeset at the 10pt default instead of its own size (#536).
fn keep_lone_empty_run(p: &mut ParaAccum) {
    // `flush_run` 이 막 끝났으므로 `pending` 은 비어 있다 — 남은 개체가 있었다면 이미 런이 됐다.
    if !p.runs.is_empty() {
        return;
    }
    if let Some(char_ref) = p.empty_run.take() {
        p.runs.push(Run {
            char_shape: 0,
            char_ref,
            content: vec![Inline::Text(String::new())],
        });
        // 바이트 범위를 싣지 않는다(합성 런과 같은 취급). 자기 닫힘 `<hp:run …/>` 은 저장 쪽 글 구역
        // 덮어쓰기가 받는 꼴(`</hp:run>` 으로 끝나는 범위)이 아니라, 범위를 주면 구조가 섞인 문단에서
        // 글 구역 편집을 받아 놓고 저장에서 글을 버린다. simple 문단은 문단째 다시 쓰므로 범위가 필요 없다.
        p.run_meta.push(RunMeta {
            span: None,
            structural: false,
        });
    }
}

/// The elements of a body paragraph ([`ParaSource::elements`]): none without text to edit, nor beside a table — that
/// one is a block of its own, saved on its own.
fn elements_around_text(p: &ParaAccum, text_zone: Option<TextZone>) -> Vec<CellElement> {
    let elements = p.cell.as_ref().map(|c| c.elements.as_slice());
    let elements = elements.unwrap_or_default();
    let has_table = p.hosts_table || elements.iter().any(|e| e.role == CellElementRole::Table);
    if p.simple || has_table || (text_zone.is_none() && para_text_so_far(p).trim().is_empty()) {
        return Vec::new();
    }
    elements.to_vec()
}

/// The paragraph's editable TEXT window (W4.2), or `None` when a text edit could not be spliced
/// back without losing or duplicating something.
///
/// Accepted shape: every run that carries structural XML (secPr/ctrl/pic/equation/tbl/…) is
/// TEXT-FREE, and the text-bearing runs are contiguous — both in the run list and in the section
/// bytes (no stray sibling element wedged between them). Then the serializer can replace exactly
/// those runs' byte range and leave the rest of the `<hp:p>` verbatim.
///
/// The common win is a section's FIRST paragraph: `<hp:run>` #0 holds `<hp:secPr>`+`<hp:ctrl>` with
/// no text, `<hp:run>` #1 holds the title text. Rejected: an object run that also carries text (its
/// text would appear both verbatim and in the spliced runs), an object between two text runs (we
/// could not tell where the object belongs in the new text), a synthetic run with no span.
fn compute_text_zone(p: &ParaAccum) -> Option<TextZone> {
    if p.runs.len() != p.run_meta.len() {
        return None; // defensive: meta desync ⇒ refuse rather than splice blind
    }
    let text_len = |r: &Run| -> usize {
        r.content
            .iter()
            .map(|i| match i {
                Inline::Text(t) => t.len(),
                _ => 0,
            })
            .sum()
    };
    let mut lo: Option<usize> = None;
    let mut hi = 0usize;
    for (i, m) in p.run_meta.iter().enumerate() {
        if m.structural || m.span.is_none() {
            if text_len(&p.runs[i]) > 0 {
                return None;
            }
            continue;
        }
        lo.get_or_insert(i);
        hi = i + 1;
    }
    let lo = lo?;
    // Contiguous in the run list …
    if p.run_meta[lo..hi]
        .iter()
        .any(|m| m.structural || m.span.is_none())
    {
        return None;
    }
    // … and contiguous in the bytes (nothing but these runs inside the spliced range).
    let spans: Vec<(usize, usize)> = p.run_meta[lo..hi].iter().filter_map(|m| m.span).collect();
    if spans.len() != hi - lo || spans.windows(2).any(|w| w[0].1 != w[1].0) {
        return None;
    }
    Some(TextZone {
        runs: (lo, hi),
        span: (spans[0].0, spans[spans.len() - 1].1),
        text_edited: false, // 파싱 직후 = 원본 바이트와 일치
    })
}

/// Append a non-text inline to the innermost in-progress paragraph's OPEN-run pending list.
/// A no-op when no paragraph is open (stray object outside `<hp:p>`, which OWPML does not produce).
fn push_pending(paras: &mut [ParaAccum], inl: Inline) {
    if let Some(p) = paras.last_mut() {
        p.pending.push(inl);
    }
}

/// Per-column widths (HWPUNIT) from captured cell geometry (issue #196 Batch C). Single-column cells
/// give exact widths; a column that appears ONLY under a span gets the leftover (fixpoint); anything
/// still unresolved keeps the 1800 fallback. Mirrors the .hwp lift's `derive_col_widths`. Always
/// returns `cols` POSITIVE entries so `place::column_offsets` uses them (its all-`>0` guard).
fn derive_col_widths_hwpx(geoms: &[CellGeom], cols: usize) -> Vec<i32> {
    if cols == 0 {
        return Vec::new();
    }
    let mut w = vec![0i64; cols];
    let mut known = vec![false; cols];
    // 1) Single-column cells give exact column widths (max across rows).
    for g in geoms {
        if g.col_span <= 1 && g.col < cols && g.width > 0 {
            w[g.col] = w[g.col].max(g.width as i64);
            known[g.col] = true;
        }
    }
    // 2) Resolve span-only columns: a span's width minus its known columns, split among the unknown.
    let mut changed = true;
    while changed {
        changed = false;
        for g in geoms {
            let span = g.col_span.max(1);
            if span <= 1 || g.col >= cols {
                continue;
            }
            let end = (g.col + span).min(cols);
            let unknown: Vec<usize> = (g.col..end).filter(|&i| !known[i]).collect();
            if unknown.is_empty() {
                continue;
            }
            let known_sum: i64 = (g.col..end).filter(|&i| known[i]).map(|i| w[i]).sum();
            if (g.width as i64) <= known_sum {
                continue;
            }
            let each = (g.width as i64 - known_sum) / unknown.len() as i64;
            if each <= 0 {
                continue;
            }
            for &i in &unknown {
                w[i] = each;
                known[i] = true;
            }
            changed = true;
        }
    }
    w.iter()
        .map(|&x| if x <= 0 { 1800 } else { x as i32 })
        .collect()
}

/// Per-row minimum-height floors (HWPUNIT) from stored cell heights (issue #196 Batch C) — honored as a FLOOR by
/// `hwp_typeset::apply_row_overrides` (a 0 leaves the row content-sized).
fn stored_row_heights_hwpx(geoms: &[CellGeom], rows: usize) -> Vec<i32> {
    hwp_model::document::rows_from_cell_heights(
        geoms.iter().map(|g| (g.row, g.row_span, g.height)),
        rows,
    )
}

/// Mark the innermost in-progress paragraph as non-re-emittable (it has structural children), and
/// the OPEN run with it — a run holding structural XML can only ever be re-emitted verbatim, so
/// W4.2's text zone must exclude it (`compute_text_zone`).
fn mark_not_simple(paras: &mut [ParaAccum]) {
    if let Some(p) = paras.last_mut() {
        p.simple = false;
        if p.cur_run.is_some() {
            p.cur_run_structural = true;
        }
    }
}

fn attr_usize(e: &BytesStart, name: &[u8]) -> Option<usize> {
    for a in e.attributes().flatten() {
        if a.key.local_name().as_ref() == name {
            return std::str::from_utf8(&a.value).ok()?.trim().parse().ok();
        }
    }
    None
}

fn attr_str(e: &BytesStart, name: &[u8]) -> Option<String> {
    for a in e.attributes().flatten() {
        if a.key.local_name().as_ref() == name {
            return Some(String::from_utf8_lossy(&a.value).into_owned());
        }
    }
    None
}

/// An OWPML boolean attribute — `1`/`true` · `0`/`false` (some converters write the words). Anything
/// else (or absent) is `None`.
fn attr_flag(e: &BytesStart, name: &[u8]) -> Option<bool> {
    match attr_str(e, name)?.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

fn attr_i32(e: &BytesStart, name: &[u8]) -> Option<i32> {
    for a in e.attributes().flatten() {
        if a.key.local_name().as_ref() == name {
            return std::str::from_utf8(&a.value).ok()?.trim().parse().ok();
        }
    }
    None
}

/// #543 — `<hp:caption side fullSz width gap lastWidth>` → [`TableCaption`] (paragraphs filled in later). The
/// same values the .hwp lift reads (a `.hwp` and its HWPX twin store `width 8504 · spacing 850 · max_width
/// 48047` as `width="8504" gap="850" lastWidth="48047"`): `side` → position, `gap` → spacing (caption ↔ table),
/// `width` → side-caption width, `lastWidth` → the top/bottom text width bound, `fullSz` → include margin.
fn read_table_caption(e: &BytesStart) -> TableCaption {
    TableCaption {
        position: match attr_str(e, b"side").as_deref().map(str::trim) {
            Some("LEFT") => TableCaptionPosition::Left,
            Some("RIGHT") => TableCaptionPosition::Right,
            Some("TOP") => TableCaptionPosition::Top,
            _ => TableCaptionPosition::Bottom,
        },
        blocks: Vec::new(),
        spacing: attr_i32(e, b"gap").unwrap_or(0).max(0),
        width: attr_i32(e, b"width").unwrap_or(0).max(0),
        max_width: attr_i32(e, b"lastWidth").unwrap_or(0).max(0),
        include_margin: matches!(
            attr_str(e, b"fullSz").as_deref().map(str::trim),
            Some("1" | "true")
        ),
    }
}

/// `<hp:pos vertOffset horzOffset>` (#542): 한글은 음수 오프셋을 부호 없는 32비트로 쓴다
/// (`4294967146` = −150). i32 로 바로 읽으면 실패해 0 이 되므로, 넓게 읽어 32비트로 감는다.
fn attr_offset(e: &BytesStart, name: &[u8]) -> i32 {
    attr_str(e, name)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|v| v as i32)
        .unwrap_or(0)
}

/// 각주 장식 문자(`prefixChar`/`suffixChar`) → WChar 코드포인트. OWPML 은 보통 숫자 코드
/// (`suffixChar="41"` = `)`)로 쓰지만 리터럴 문자를 쓰는 변환기도 있어 둘 다 받는다. 없으면 0.
fn attr_wchar(e: &BytesStart, name: &[u8]) -> u16 {
    let Some(v) = attr_str(e, name) else {
        return 0;
    };
    let v = v.trim();
    if let Ok(n) = v.parse::<u16>() {
        return n;
    }
    v.chars().next().map(|c| c as u32 as u16).unwrap_or(0)
}

fn attr_u64(e: &BytesStart, name: &[u8]) -> Option<u64> {
    for a in e.attributes().flatten() {
        if a.key.local_name().as_ref() == name {
            return std::str::from_utf8(&a.value).ok()?.trim().parse().ok();
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn inline_fwspace_tab_nbspace_carry_as_text_and_stay_simple() {
        // `<hp:fwSpace/>` etc. are inline TEXT, not structure: they must become characters (so the
        // line-breaker sees the space) AND keep the paragraph simple/editable — the old code dropped
        // them and marked the paragraph non-simple, gluing "라벨(Problem)" into a mid-word wrap.
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:t>1. 문제인식</hp:t><hp:fwSpace/><hp:t>(Problem)</hp:t><hp:tab/><hp:nbSpace/></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let p = blocks
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .expect("paragraph");
        let text: String = p
            .runs
            .iter()
            .flat_map(|r| r.content.iter())
            .filter_map(|i| match i {
                Inline::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "1. 문제인식\u{3000}(Problem)\t\u{00A0}");
        assert!(
            p.source.as_ref().is_some_and(|s| s.simple),
            "inline whitespace must NOT make the paragraph non-simple"
        );
    }

    #[test]
    fn self_closing_empty_run_keeps_paragraph_simple() {
        // #506 — `<hp:run charPrIDRef="40"/>` (글 없는 빈 런, 빈 간격 문단)는 구조가 아니다. 이게 non-simple 로 읽히면 그 빈 줄은
        // `editable:false` 라 클릭해도 캐럿이 서지 않는다.
        let only = first_para(&sec(
            r#"<hp:p id="1" paraPrIDRef="35"><hp:run charPrIDRef="40"/><hp:linesegarray><hp:lineseg textpos="0" vertpos="0"/></hp:linesegarray></hp:p>"#,
        ));
        assert!(
            only.source.as_ref().is_some_and(|s| s.simple),
            "빈 런만 있는 문단은 simple"
        );
        // #536 — 그 런은 빈 런 하나로 남는다(글자 모양 참조 그대로). 열고 닫는 꼴과 같은 IR 이다.
        let paired = first_para(&sec(
            r#"<hp:p id="1" paraPrIDRef="35"><hp:run charPrIDRef="40"></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0"/></hp:linesegarray></hp:p>"#,
        ));
        assert_eq!(only.runs.len(), 1);
        assert_eq!(only.runs[0].char_ref.as_deref(), Some("40"));
        assert_eq!(
            format!("{:?}", only.runs[0].content),
            format!("{:?}", paired.runs[0].content)
        );
        assert_eq!(only.runs.len(), paired.runs.len());
        // 자기 닫힘 런이 여럿이면 첫 런의 글자 모양 하나만 남는다.
        let two = first_para(&sec(
            r#"<hp:p><hp:run charPrIDRef="7"/><hp:run charPrIDRef="8"/></hp:p>"#,
        ));
        assert_eq!(two.runs.len(), 1);
        assert_eq!(two.runs[0].char_ref.as_deref(), Some("7"));
        // 글이 있는 런과 섞여도 simple(빈 런은 버려진다 — 글 런은 그대로)
        let mixed = first_para(&sec(
            r#"<hp:p><hp:run charPrIDRef="1"/><hp:run charPrIDRef="2"><hp:t>가</hp:t></hp:run></hp:p>"#,
        ));
        assert!(mixed.source.as_ref().is_some_and(|s| s.simple));
        assert_eq!(mixed.runs.len(), 1);
        assert_eq!(mixed.runs[0].char_ref.as_deref(), Some("2"));
        // 진짜 구조(자기 닫힘 ctrl · 그림 · 표)는 그대로 non-simple — 느슨해지지 않았다
        for body in [
            r#"<hp:p><hp:run charPrIDRef="1"><hp:ctrl/></hp:run></hp:p>"#,
            r#"<hp:p><hp:run charPrIDRef="1"><hp:colPr/></hp:run></hp:p>"#,
        ] {
            let p = first_para(&sec(body));
            assert!(!p.source.as_ref().unwrap().simple, "{body}");
        }
    }

    /// Parse one `<hs:sec>` and hand back its first top-level paragraph (W4.2 zone tests).
    /// #536 리뷰 — 구조가 섞여 simple 이 아닌 문단에서 자기 닫힘 런 하나만 남으면 그 런은 글 구역(text zone)이
    /// 되지 않는다. 범위를 주면 편집을 받아 놓고 저장(`</hp:run>` 으로 끝나는 범위만 덮어씀)에서 글을 버린다.
    #[test]
    fn lone_empty_run_in_a_structural_paragraph_opens_no_text_zone() {
        let p = first_para(&sec(
            r#"<hp:p id="1"><hp:run charPrIDRef="1"/><hp:unknownStructure/></hp:p>"#,
        ));
        let src = p.source.as_ref().expect("source");
        assert!(!src.simple, "구조 자식이 있으면 non-simple");
        assert_eq!(p.runs.len(), 1, "빈 런은 글자 모양 때문에 남는다");
        assert_eq!(p.runs[0].char_ref.as_deref(), Some("1"));
        assert!(src.text_zone.is_none(), "자기 닫힘 런은 글 구역이 아니다");
    }

    /// #536 — 이슈의 재현은 표 간격 행(칸 안 빈 문단)이다. 칸 문단도 자기 닫힘 런의 글자 모양을 갖고, 그 런은 칸을
    /// 품은 바깥 문단이 아니라 칸 문단에 붙는다.
    #[test]
    fn lone_empty_run_in_a_cell_keeps_the_cell_paragraph_char_shape() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="3">
          <hp:tbl rowCnt="1" colCnt="1">
            <hp:tr><hp:tc>
              <hp:cellAddr colAddr="0" rowAddr="0"/>
              <hp:cellSpan colSpan="1" rowSpan="1"/>
              <hp:subList><hp:p><hp:run charPrIDRef="9"/></hp:p></hp:subList>
            </hp:tc></hp:tr>
          </hp:tbl>
        </hp:run></hp:p></hs:sec>"#;
        let blocks = parse_sec(xml);
        let table = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        let Block::Paragraph(cell_para) = &table.cells[0].blocks[0] else {
            panic!("cell paragraph");
        };
        assert_eq!(cell_para.runs.len(), 1);
        assert_eq!(cell_para.runs[0].char_ref.as_deref(), Some("9"));
        assert_eq!(format!("{:?}", cell_para.runs[0].content), r#"[Text("")]"#);
        // 표를 품은 바깥 문단은 칸의 빈 런을 가져가지 않는다.
        let host_refs: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(
                    p.runs
                        .iter()
                        .map(|r| r.char_ref.clone())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(!host_refs.contains(&Some("9".to_string())), "{host_refs:?}");
    }

    fn first_para(xml: &str) -> Paragraph {
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        blocks
            .into_iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .expect("paragraph")
    }

    fn sec(body: &str) -> String {
        format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{body}</hs:sec>"#)
    }

    /// W4.2 ① — a section's first paragraph (secPr host) is NON-simple but its title run is editable.
    #[test]
    fn secpr_host_paragraph_gets_a_text_zone_excluding_the_structural_run() {
        let xml = sec(concat!(
            "<hp:p>",
            r#"<hp:run charPrIDRef="0"><hp:secPr id=""><hp:grid lineGrid="0"/></hp:secPr><hp:ctrl><hp:colPr id=""/></hp:ctrl></hp:run>"#,
            r#"<hp:run charPrIDRef="7"><hp:t>제목</hp:t></hp:run>"#,
            "<hp:linesegarray><hp:lineseg textpos=\"0\"/></hp:linesegarray>",
            "</hp:p>",
        ));
        let p = first_para(&xml);
        let src = p.source.as_ref().expect("top-level source");
        assert!(!src.simple, "secPr host stays non-simple");
        let z = src.text_zone.expect("text zone");
        assert_eq!(z.runs, (1, 2), "구조 런 0 은 구역 밖, 텍스트 런 1 만 안");
        assert!(!z.text_edited);
        // The zone's bytes really are that `<hp:run>` element.
        let s = &xml[z.span.0..z.span.1];
        assert!(s.starts_with("<hp:run") && s.ends_with("</hp:run>"), "{s}");
        assert!(s.contains("제목") && !s.contains("secPr"), "{s}");
    }

    /// W4.2 ② — an OBJECT paragraph opens too, as long as the object run carries no text of its own
    /// (그림/수식 런이 텍스트 구역 밖에 있으면 그 바이트는 그대로 살아남는다).
    #[test]
    fn object_paragraph_with_textless_object_run_gets_a_text_zone() {
        let xml = sec(concat!(
            "<hp:p>",
            r#"<hp:run charPrIDRef="0"><hp:pic><hp:sz width="100" height="50"/><hc:img binaryItemIDRef="image1"/></hp:pic></hp:run>"#,
            r#"<hp:run charPrIDRef="1"><hp:t>캡션</hp:t></hp:run>"#,
            "</hp:p>",
        ))
        .replace("xmlns:hp=\"p\"", "xmlns:hp=\"p\" xmlns:hc=\"c\"");
        let p = first_para(&xml);
        let z = p
            .source
            .as_ref()
            .and_then(|s| s.text_zone)
            .expect("object paragraph text zone");
        assert_eq!(z.runs, (1, 2));
    }

    /// W4.2 거부 ① — 개체 런이 **자기 텍스트**를 들고 있으면 구역을 만들지 않는다. 만들었다면 그
    /// 텍스트가 verbatim 바이트와 새로 쓴 런 양쪽에 나타나 **중복**된다.
    #[test]
    fn object_run_carrying_text_refuses_the_text_zone() {
        let xml = sec(concat!(
            "<hp:p>",
            r#"<hp:run charPrIDRef="0"><hp:t>앞말</hp:t><hp:pic><hc:img binaryItemIDRef="image1"/></hp:pic></hp:run>"#,
            r#"<hp:run charPrIDRef="1"><hp:t>뒷말</hp:t></hp:run>"#,
            "</hp:p>",
        ))
        .replace("xmlns:hp=\"p\"", "xmlns:hp=\"p\" xmlns:hc=\"c\"");
        let p = first_para(&xml);
        assert!(
            p.source.as_ref().and_then(|s| s.text_zone).is_none(),
            "텍스트를 든 개체 런이 있으면 거부해야 한다"
        );
    }

    /// W4.2 거부 ② — 개체 런이 텍스트 런 **사이**에 끼면 새 텍스트에서 개체 위치를 알 수 없다.
    #[test]
    fn object_run_between_text_runs_refuses_the_text_zone() {
        let xml = sec(concat!(
            "<hp:p>",
            r#"<hp:run charPrIDRef="1"><hp:t>앞말</hp:t></hp:run>"#,
            r#"<hp:run charPrIDRef="0"><hp:pic><hc:img binaryItemIDRef="image1"/></hp:pic></hp:run>"#,
            r#"<hp:run charPrIDRef="1"><hp:t>뒷말</hp:t></hp:run>"#,
            "</hp:p>",
        ))
        .replace("xmlns:hp=\"p\"", "xmlns:hp=\"p\" xmlns:hc=\"c\"");
        let p = first_para(&xml);
        assert!(
            p.source.as_ref().and_then(|s| s.text_zone).is_none(),
            "텍스트 런 사이의 개체는 거부해야 한다"
        );
    }

    /// W4.2 거부 ③ — 텍스트 런이 하나도 없으면 붙일 자리가 없다(표 호스트 문단 등).
    #[test]
    fn structural_only_paragraph_has_no_text_zone() {
        let xml = sec(concat!(
            "<hp:p>",
            r#"<hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl></hp:run>"#,
            "</hp:p>",
        ));
        let p = first_para(&xml);
        assert!(p.source.as_ref().and_then(|s| s.text_zone).is_none());
    }

    /// Collect every inline of a parsed section, depth-first (paragraph runs + table cell bodies).
    fn all_inlines(blocks: &[Block]) -> Vec<Inline> {
        let mut out = Vec::new();
        fn walk(bs: &[Block], out: &mut Vec<Inline>) {
            for b in bs {
                match b {
                    Block::Paragraph(p) => {
                        for r in &p.runs {
                            out.extend(r.content.iter().cloned());
                        }
                    }
                    Block::Table(t) => {
                        for c in &t.cells {
                            walk(&c.blocks, out);
                        }
                    }
                }
            }
        }
        walk(blocks, &mut out);
        out
    }

    fn parse_sec(xml: &str) -> Vec<Block> {
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        blocks
    }

    /// 수식 회귀 잠금: `<hp:equation>` 은 예전에 `other =>` 폴백에서 **통째로 버려졌다**(렌더 SVG에
    /// 글리프 0개 — 스텁 박스조차 없었다). 이제 스크립트/표시속성/예약 박스를 `Inline::Equation`
    /// 으로 살린다. `<hp:script>` 텍스트는 `<hp:t>` 전용 `in_t` 와 분리된 경로로 잡아야 한다.
    #[test]
    fn equation_is_lifted_with_script_and_display_attrs() {
        let xml = r##"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run charPrIDRef="7"><hp:t>앞</hp:t>
          <hp:equation id="9" version="Equation Version 60" baseLine="70" textColor="#FF0000" baseUnit="1200" lineMode="CHAR" font="HYhwpEQ">
            <hp:sz width="4300" height="2100" widthRelTo="ABSOLUTE" heightRelTo="ABSOLUTE" protect="0"/>
            <hp:pos treatAsChar="0"/><hp:outMargin left="56" right="56" top="0" bottom="0"/>
            <hp:script>1 over 2 + sqrt {a &lt; b}</hp:script>
          </hp:equation><hp:t>뒤</hp:t></hp:run></hp:p></hs:sec>"##;
        let blocks = parse_sec(xml);
        let eq = all_inlines(&blocks)
            .into_iter()
            .find_map(|i| match i {
                Inline::Equation(e) => Some(e),
                _ => None,
            })
            .expect("`<hp:equation>` 은 Inline::Equation 이어야 한다");
        assert_eq!(eq.script, "1 over 2 + sqrt {a < b}");
        assert_eq!((eq.width, eq.height), (4300, 2100));
        assert_eq!(eq.font, "HYhwpEQ");
        assert_eq!(eq.base_unit, 1200);
        assert_eq!(eq.baseline, 70);
        assert_eq!(eq.color, Color::from_hex("#FF0000").unwrap());
        assert_eq!(eq.version, "Equation Version 60");
        assert!(
            !eq.treat_as_char,
            "floating equation placement survives parse"
        );
        // 파생 캐시는 rhwp 의존 → 항상 None(렌더러가 스텁 박스로 폴백).
        assert!(eq.rendered_svg.is_none());
        // 주변 텍스트는 그대로 살아 있어야 한다("사용자 콘텐츠 삭제 금지").
        let text: String = all_inlines(&blocks)
            .iter()
            .filter_map(|i| match i {
                Inline::Text(t) => Some(t.trim().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "앞뒤");
        // 구조적 자식 → 재출력 시 바이트 그대로(직렬화 대칭의 축).
        let Block::Paragraph(p) = &blocks[0] else {
            panic!("문단")
        };
        assert!(!p.source.as_ref().unwrap().simple);
    }

    /// 수식 스크립트를 CDATA 로 쓰는 변환기도 있다(수식엔 `<`/`&` 가 흔하다).
    #[test]
    fn equation_script_accepts_cdata() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run>
          <hp:equation><hp:sz width="10" height="10"/><hp:script><![CDATA[x^2 < y]]></hp:script></hp:equation>
        </hp:run></hp:p></hs:sec>"#;
        let eq = all_inlines(&parse_sec(xml))
            .into_iter()
            .find_map(|i| match i {
                Inline::Equation(e) => Some(e),
                _ => None,
            })
            .expect("CDATA 스크립트도 잡아야 한다");
        assert_eq!(eq.script, "x^2 < y");
    }

    /// 필드(하이퍼링크) 범위 회귀 잠금: `<hp:fieldBegin>`/`<hp:fieldEnd>` 는 예전에 버려져
    /// 하이퍼링크 범위가 통째로 소실됐다. id 짝과 Command(URL)까지 살린다.
    #[test]
    fn field_begin_end_are_lifted_with_command_and_pairing() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p>
          <hp:run charPrIDRef="1"><hp:ctrl><hp:fieldBegin id="2110609883" type="HYPERLINK" name="" editable="1">
            <hp:parameters cnt="2" name=""><hp:integerParam name="Prop">9</hp:integerParam>
            <hp:stringParam name="Command" xml:space="preserve">http\://www.hometax.go.kr);1;0;0;</hp:stringParam></hp:parameters>
          </hp:fieldBegin></hp:ctrl></hp:run>
          <hp:run charPrIDRef="6"><hp:t>국세청</hp:t></hp:run>
          <hp:run charPrIDRef="1"><hp:ctrl><hp:fieldEnd beginIDRef="2110609883" fieldid="627272811"/></hp:ctrl><hp:t/></hp:run>
        </hp:p></hs:sec>"#;
        let inls = all_inlines(&parse_sec(xml));
        let begin = inls
            .iter()
            .find_map(|i| match i {
                Inline::FieldBegin(m) => Some(m.clone()),
                _ => None,
            })
            .expect("FieldBegin");
        assert_eq!(begin.id, 2110609883);
        assert_eq!(begin.field_type, "HYPERLINK");
        assert_eq!(begin.command, "http\\://www.hometax.go.kr);1;0;0;");
        assert!(
            inls.iter()
                .any(|i| matches!(i, Inline::FieldEnd(id) if *id == begin.id)),
            "짝이 맞는 FieldEnd 가 있어야 한다"
        );
        // 문서 순서 보존: begin → 텍스트 → end.
        let order: Vec<&str> = inls
            .iter()
            .filter_map(|i| match i {
                Inline::FieldBegin(_) => Some("b"),
                Inline::FieldEnd(_) => Some("e"),
                Inline::Text(t) if !t.is_empty() => Some("t"),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["b", "t", "e"]);
    }

    /// benchmark1.hwpx 실물은 같은 문단에서 `fieldEnd` 가 `fieldBegin` **앞**에 온다(한컴이 실제로
    /// 그렇게 쓴다). 순서를 그대로 보존해야 범위가 뒤집히지 않는다.
    #[test]
    fn field_markers_keep_document_order_even_when_end_precedes_begin() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p>
          <hp:run charPrIDRef="0"><hp:ctrl><hp:fieldEnd beginIDRef="17" fieldid="17"/></hp:ctrl></hp:run>
          <hp:run charPrIDRef="0"><hp:ctrl><hp:fieldBegin id="17" type="HYPERLINK"><hp:parameters cnt="1" name=""><hp:stringParam name="Command">u</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl></hp:run>
        </hp:p></hs:sec>"#;
        let order: Vec<&str> = all_inlines(&parse_sec(xml))
            .iter()
            .filter_map(|i| match i {
                Inline::FieldBegin(_) => Some("b"),
                Inline::FieldEnd(_) => Some("e"),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["e", "b"]);
    }

    /// 이슈 78: 메모 필드 본문(`fieldBegin type="MEMO"` 의 내부 subList)은 셀 조판으로 새면 안 된다.
    /// 보이는 셀 글자(`35%`)만 남고, 풍선 안 장문은 버려진다(호스트는 non-simple → XML 왕복).
    #[test]
    fn memo_field_body_does_not_leak_into_table_cell() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1" noAdjust="0"><hp:tr>
          <hp:tc><hp:subList lineWrap="BREAK">
            <hp:p><hp:run>
              <hp:ctrl><hp:fieldBegin id="9" type="MEMO">
                <hp:parameters cnt="1" name=""><hp:stringParam name="Command">MEMO</hp:stringParam></hp:parameters>
                <hp:subList>
                  <hp:p><hp:run><hp:t>풍선장문 논술형 35% 이상 단, 보통교과의 체육·예술</hp:t></hp:run></hp:p>
                </hp:subList>
              </hp:fieldBegin></hp:ctrl>
              <hp:t>35%</hp:t>
              <hp:ctrl><hp:fieldEnd beginIDRef="9"/></hp:ctrl>
            </hp:run></hp:p>
          </hp:subList>
          <hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/>
          <hp:cellSz width="3215" height="2928"/>
          </hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let blocks = parse_sec(xml);
        let text = body_text(&blocks);
        assert!(
            text.contains("35%"),
            "셀에 보이는 글자가 있어야 한다: {text}"
        );
        assert!(
            !text.contains("풍선장문"),
            "메모 풍선 본문이 셀/본문으로 샜다: {text}"
        );
        assert!(
            !text.contains("보통교과"),
            "메모 풍선 장문이 셀/본문으로 샜다: {text}"
        );
        let inls = all_inlines(&blocks);
        assert!(
            inls.iter()
                .any(|i| matches!(i, Inline::FieldBegin(m) if m.id == 9 && m.field_type == "MEMO")),
            "FieldBegin 마커는 남아야 한다"
        );
        assert!(
            inls.iter()
                .any(|i| matches!(i, Inline::FieldEnd(id) if *id == 9)),
            "FieldEnd 마커는 남아야 한다"
        );
        let cell_paras = blocks.iter().find_map(|b| match b {
            Block::Table(t) => t.cells.first().map(|c| {
                c.blocks
                    .iter()
                    .filter(|b| matches!(b, Block::Paragraph(p) if !p.is_table_anchor))
                    .count()
            }),
            _ => None,
        });
        assert_eq!(cell_paras, Some(1), "메모 문단이 셀에 추가되면 안 된다");
    }

    /// 이슈 80: 도형 텍스트상자(`<hp:drawText><hp:subList>`) 문단은 본문이 아니다.
    /// 프레임이 없으면 커버 제목·글상자가 본문 스트림에 끼어 문단 짝이 밀린다.
    #[test]
    fn draw_text_body_does_not_leak_into_section_blocks() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run>
          <hp:container>
            <hp:rect>
              <hp:drawText>
                <hp:subList>
                  <hp:p><hp:run><hp:t>ZZDRAWTEXTZZ</hp:t></hp:run></hp:p>
                </hp:subList>
              </hp:drawText>
            </hp:rect>
          </hp:container>
          <hp:t>본문 한 줄</hp:t>
        </hp:run></hp:p></hs:sec>"#;
        let blocks = parse_sec(xml);
        let text = body_text(&blocks);
        assert!(text.contains("본문 한 줄"), "본문은 그대로: {text}");
        assert!(
            !text.contains("ZZDRAWTEXTZZ"),
            "도형 글상자가 본문으로 샜다: {text}"
        );
        assert_eq!(blocks.len(), 1, "호스트 문단 하나뿐");
    }

    /// 이슈 80: 표 캡션(`<hp:caption><hp:subList>`)도 본문 문단 스트림이 아니다.
    #[test]
    fn table_caption_does_not_leak_into_section_blocks() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run>
          <hp:tbl rowCnt="1" colCnt="1">
            <hp:caption>
              <hp:subList>
                <hp:p><hp:run><hp:t>ZZCAPTIONZZ</hp:t></hp:run></hp:p>
              </hp:subList>
            </hp:caption>
            <hp:tr><hp:tc>
              <hp:cellAddr colAddr="0" rowAddr="0"/>
              <hp:cellSpan colSpan="1" rowSpan="1"/>
              <hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList>
            </hp:tc></hp:tr>
          </hp:tbl>
        </hp:run></hp:p></hs:sec>"#;
        let blocks = parse_sec(xml);
        let text = body_text(&blocks);
        assert!(text.contains("셀"), "셀 글자는 있어야 한다: {text}");
        assert!(
            !text.contains("ZZCAPTIONZZ"),
            "표 캡션이 본문으로 샜다: {text}"
        );
        let n_para = blocks
            .iter()
            .filter(|b| matches!(b, Block::Paragraph(p) if !p.is_table_anchor))
            .count();
        assert_eq!(n_para, 0, "캡션이 본문 문단으로 나오면 안 된다");
    }

    /// 셀 안 글상자는 rhwp 셀 문단 스트림에 남는다 — 본문 격리만 하고 셀 짝은 건드리지 않는다.
    #[test]
    fn draw_text_inside_cell_stays_in_the_cell() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run>
          <hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc>
            <hp:cellAddr colAddr="0" rowAddr="0"/>
            <hp:cellSpan colSpan="1" rowSpan="1"/>
            <hp:subList>
              <hp:p><hp:run>
                <hp:t>셀</hp:t>
                <hp:rect>
                  <hp:drawText>
                    <hp:subList>
                      <hp:p><hp:run><hp:t>ZZCELLBOXZZ</hp:t></hp:run></hp:p>
                    </hp:subList>
                  </hp:drawText>
                </hp:rect>
              </hp:run></hp:p>
            </hp:subList>
          </hp:tc></hp:tr></hp:tbl>
        </hp:run></hp:p></hs:sec>"#;
        let blocks = parse_sec(xml);
        let text = body_text(&blocks);
        assert!(text.contains("셀"), "셀 글자: {text}");
        assert!(
            text.contains("ZZCELLBOXZZ"),
            "셀 안 글상자는 셀에 남아야 한다: {text}"
        );
    }

    /// 실물 회귀(이슈 80): 재난안전 HWPX 의 본문 문단 수는 rhwp 의 754+10(구역1) 과 같아야 한다.
    /// drawText/caption 이 새면 ~82개가 더 생긴다.
    #[test]
    fn disaster_hwpx_body_para_count_matches_source_stream() {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpxlib_corpus/error/20250808/2015년_12월_재난안전종합상황_분석_및_전망.hwpx"
        );
        let Ok(bytes) = std::fs::read(p) else {
            return;
        };
        let doc = parse_semantic(&bytes).expect("parse");
        let n: usize = doc
            .sections
            .iter()
            .map(|s| {
                s.blocks
                    .iter()
                    .filter(|b| matches!(b, Block::Paragraph(_)))
                    .count()
            })
            .sum();
        assert_eq!(
            n, 764,
            "drawText/caption 누수면 본문 문단이 764보다 크다 (got {n})"
        );
    }

    /// 파라미터 없는 self-closing `<hp:fieldBegin/>` 도 실물에 있다.
    #[test]
    fn self_closing_field_begin_is_lifted() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:ctrl><hp:fieldBegin id="5" type="CLICK_HERE"/></hp:ctrl></hp:run></hp:p></hs:sec>"#;
        assert!(all_inlines(&parse_sec(xml)).iter().any(
            |i| matches!(i, Inline::FieldBegin(m) if m.id == 5 && m.field_type == "CLICK_HERE")
        ));
    }

    /// 표 셀 안의 수식/필드도 살아야 한다(셀 본문은 별도 blocks 프레임을 탄다).
    #[test]
    fn equation_and_field_inside_table_cell_survive() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1"><hp:tr>
          <hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:subList>
            <hp:p><hp:run><hp:t>셀</hp:t><hp:equation><hp:sz width="900" height="600"/><hp:script>a over b</hp:script></hp:equation></hp:run></hp:p>
          </hp:subList></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let inls = all_inlines(&parse_sec(xml));
        assert!(inls.iter().any(
            |i| matches!(i, Inline::Equation(e) if e.script == "a over b" && e.height == 600)
        ));
        assert!(inls
            .iter()
            .any(|i| matches!(i, Inline::Text(t) if t.trim() == "셀")));
    }

    #[test]
    fn parses_paragraphs_and_table() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p">
          <hp:p><hp:run><hp:t>첫 문단</hp:t></hp:run></hp:p>
          <hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2">
            <hp:tr>
              <hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/>
                <hp:subList><hp:p><hp:run><hp:t>셀A</hp:t></hp:run></hp:p></hp:subList></hp:tc>
              <hp:tc><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/>
                <hp:subList><hp:p><hp:run><hp:t>셀B</hp:t></hp:run></hp:p></hp:subList></hp:tc>
            </hp:tr>
          </hp:tbl></hp:run></hp:p>
        </hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        // one paragraph + one table
        assert!(blocks.iter().any(|b| matches!(b, Block::Paragraph(_))));
        let tbl = blocks.iter().find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        });
        let tbl = tbl.expect("table parsed");
        assert_eq!((tbl.rows, tbl.cols), (1, 2));
        assert_eq!(tbl.cells.len(), 2);
        // cell text round-trips into the AST
        let doc_text = {
            let mut s = SemanticDoc::default();
            s.sections.push(Section {
                blocks,
                ..Default::default()
            });
            s.plain_text()
        };
        assert!(doc_text.contains("첫 문단"));
        assert!(doc_text.contains("셀A") && doc_text.contains("셀B"));
    }

    #[test]
    fn parse_in_makes_existing_formatting_readable() {
        // P1: parse_semantic fills header_pools; an existing bold/colored run is readable by value.
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpx/FormattingShowcase.hwpx"
        );
        let doc = parse_semantic(&std::fs::read(p).unwrap()).unwrap();
        assert!(!doc.header_pools.char.is_empty(), "charPr pool parsed");
        assert!(!doc.header_pools.para.is_empty(), "paraPr pool parsed");
        // The showcase's "굵은 텍스트" run uses charPrIDRef 7 (bold + blue). Find a run with that ref
        // and confirm its formatting is now READABLE from the AST.
        let bold_ref = doc.sections[0].blocks.iter().find_map(|b| match b {
            Block::Paragraph(pp) => pp.runs.iter().find_map(|r| {
                let cr = r.char_ref.as_deref()?;
                let cs = doc.char_shape_of_ref(cr)?;
                cs.bold.then(|| cr.to_string())
            }),
            _ => None,
        });
        let cr = bold_ref.expect("found a run whose original charPr is bold");
        assert!(
            doc.char_shape_of_ref(&cr).unwrap().bold,
            "existing bold formatting is readable"
        );
    }

    #[test]
    fn captures_source_spans_refs_and_simple_flag() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="100" paraPrIDRef="3" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>가</hp:t></hp:run><hp:run charPrIDRef="7"><hp:t>나</hp:t></hp:run></hp:p><hp:p id="200" paraPrIDRef="3"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let paras: Vec<&Paragraph> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .collect();

        // First top-level paragraph: simple, 2 runs with their charPrIDRefs preserved, valid span.
        let p0 = paras[0];
        let src = p0.source.as_ref().expect("top-level para has source");
        assert!(src.simple, "text-only paragraph is simple");
        assert_eq!(src.para_pr.as_deref(), Some("3"));
        assert_eq!(src.id.as_deref(), Some("100"));
        let (s, e) = src.span;
        assert!(
            xml[s..e].starts_with("<hp:p ") && xml[s..e].ends_with("</hp:p>"),
            "tight span: {:?}",
            &xml[s..e]
        );
        assert_eq!(p0.runs.len(), 2, "runs split per <hp:run>");
        assert_eq!(p0.runs[0].char_ref.as_deref(), Some("0"));
        assert_eq!(p0.runs[1].char_ref.as_deref(), Some("7"));

        // Second top-level paragraph WRAPS a table → NOT simple (must never be re-emitted in place).
        let wrapper = paras
            .iter()
            .find(|p| p.source.as_ref().is_some_and(|sc| !sc.simple));
        assert!(wrapper.is_some(), "table-wrapping paragraph is non-simple");
    }

    /// Batch B (#196): `<hp:secPr>` page geometry (pagePr width/height + the page margin) fills a
    /// `PageSetup` — the body box (and pagination) is the real one, not the A4/1-inch default.
    #[test]
    fn parse_page_setup_reads_secpr_geometry() {
        let sec = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:ctrl><hp:secPr><hp:pagePr landscape="WIDELY" width="59528" height="84186" gutterType="LEFT_ONLY"><hp:margin header="4252" footer="4252" gutter="0" left="5669" right="5670" top="4251" bottom="2834"/></hp:pagePr></hp:secPr></hp:ctrl></hp:run></hp:p></hs:sec>"#;
        let pg = parse_page_setup(sec).expect("secPr parsed into a PageSetup");
        assert_eq!((pg.width, pg.height), (59528, 84186));
        assert_eq!(pg.margin_left, 5669);
        assert_eq!(pg.margin_right, 5670);
        assert_eq!(pg.margin_top, 4251);
        assert_eq!(pg.margin_bottom, 2834);
        // 이슈 074: 머리말/꼬리말/제본 여백도 읽는다 — 본문 상자를 실제로 줄이는 값이라
        // 안 읽으면 쪽수를 과소 계산한다(본문 높이가 8504 HWPUNIT = 12% 더 길어졌다).
        assert_eq!(pg.margin_header, 4252);
        assert_eq!(pg.margin_footer, 4252);
        assert_eq!(pg.margin_gutter, 0);
        // 본문 높이 = 용지 − (위+머리말) − (아래+꼬리말) = 68597 (hwp_typeset::body_box 규칙).
        assert_eq!(
            pg.height - (pg.margin_top + pg.margin_header) - (pg.margin_bottom + pg.margin_footer),
            68597
        );
        assert!(!pg.landscape, "OWPML WIDELY is portrait");
        let landscape = sec.replace("WIDELY", "NARROWLY");
        let pg = parse_page_setup(&landscape).expect("landscape secPr");
        assert!(pg.landscape, "OWPML NARROWLY is landscape");
        assert_eq!(
            (pg.width, pg.height),
            (59528, 84186),
            "orientation does not rewrite OWPML's stored short/long paper edges"
        );
        // No secPr → None (the caller keeps PageSetup::default()).
        assert!(parse_page_setup("<hs:sec><hp:p/></hs:sec>").is_none());
    }

    /// #541: 구역 설정 「빈 줄 감추기」(`<hp:visibility hideFirstEmptyLine>`)를 읽는다 — secPr 안의 것만.
    #[test]
    fn parse_page_setup_reads_hide_first_empty_line() {
        let sec = |visibility: &str| {
            format!(
                r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:ctrl><hp:secPr>{visibility}<hp:pagePr landscape="WIDELY" width="59528" height="84186"><hp:margin left="5669" right="5670" top="4251" bottom="2834"/></hp:pagePr></hp:secPr></hp:ctrl></hp:run></hp:p></hs:sec>"#
            )
        };
        let vis = |v: &str| {
            format!(
                r#"<hp:visibility hideFirstHeader="0" hideFirstEmptyLine="{v}" showLineNumber="0"/>"#
            )
        };
        assert!(
            parse_page_setup(&sec(&vis("1")))
                .unwrap()
                .hide_first_empty_line
        );
        assert!(
            !parse_page_setup(&sec(&vis("0")))
                .unwrap()
                .hide_first_empty_line
        );
        assert!(
            !parse_page_setup(&sec("")).unwrap().hide_first_empty_line,
            "없으면 꺼짐"
        );
    }

    /// 이슈 074: `<hp:cellSz width>` 는 셀에 **실폭**으로 실린다 — 한글 표는 행마다 열 경계가
    /// 다를 수 있어(ragged) 열 격자 근사로는 폭이 최대 2배까지 틀리고, 그만큼 셀 글이 더
    /// 줄바꿈돼 행 높이가 부푼다.
    #[test]
    fn cell_stores_its_own_width() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1234" height="500"/></hp:tc><hp:tc><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="5678" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let t = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        let w: Vec<Option<i32>> = t.cells.iter().map(|c| c.width).collect();
        assert_eq!(w, vec![Some(1234), Some(5678)], "셀 실폭이 그대로 실린다");
    }

    /// Batch A (#196): the resolve pass points a run at the REAL charPr and a paragraph at the REAL
    /// paraPr from a two-entry pool (was: all index-0 default) — for TOP-LEVEL and NESTED CELL
    /// paragraphs — and records the interned indices so the serializer re-emits the original IDRef.
    #[test]
    fn resolve_wires_char_and_para_pools_incl_cell() {
        // A section: one top-level styled paragraph, and a 1×1 table whose cell paragraph is styled.
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p paraPrIDRef="3"><hp:run charPrIDRef="5"><hp:t>본문</hp:t></hp:run></hp:p><hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:subList><hp:p paraPrIDRef="3"><hp:run charPrIDRef="5"><hp:t>셀</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();

        // The CELL paragraph must have CAPTURED its paraPrIDRef (not just top-level ones).
        let cell_para = blocks.iter().find_map(|b| match b {
            Block::Table(t) => t.cells[0].blocks.iter().find_map(|cb| match cb {
                Block::Paragraph(p) => Some(p),
                _ => None,
            }),
            _ => None,
        });
        assert_eq!(
            cell_para.and_then(|p| p.para_ref.as_deref()),
            Some("3"),
            "nested cell paragraph captures its paraPrIDRef"
        );

        // Build a doc with a two-entry char pool + two-entry para pool (ids 0 default, 5/3 styled).
        let styled_char = CharShape {
            height: 1400,
            bold: true,
            text_color: Color::from_hex("#FF0000").unwrap(),
            ..Default::default()
        };
        let styled_para = ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        };
        let mut doc = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            ..Default::default()
        };
        doc.header_pools.char.insert(0, CharShape::default());
        doc.header_pools.char.insert(5, styled_char.clone());
        doc.header_pools.para.insert(0, ParaShape::default());
        doc.header_pools.para.insert(3, styled_para.clone());
        doc.sections.push(Section {
            blocks,
            ..Default::default()
        });

        resolve_shape_pools(&mut doc);

        // Top-level paragraph + run now point at the REAL (non-default) shapes.
        let Block::Paragraph(top) = &doc.sections[0].blocks[0] else {
            panic!("first block is a paragraph");
        };
        assert_ne!(top.para_shape, 0, "para resolved off the default");
        assert_eq!(doc.para_shapes[top.para_shape], styled_para);
        assert_ne!(top.runs[0].char_shape, 0, "char resolved off the default");
        assert_eq!(doc.char_shapes[top.runs[0].char_shape], styled_char);
        assert!(doc.hwpx_pool_char_shapes.contains(&top.runs[0].char_shape));
        assert!(doc.hwpx_pool_para_shapes.contains(&top.para_shape));

        // The NESTED CELL paragraph resolved too (dedups to the same interned indices).
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("second block is the table");
        };
        let Block::Paragraph(cp) = &t.cells[0].blocks[0] else {
            panic!("cell holds a paragraph");
        };
        assert_eq!(doc.para_shapes[cp.para_shape], styled_para);
        assert_eq!(doc.char_shapes[cp.runs[0].char_shape], styled_char);

        // A run whose ref is ABSENT from the pool keeps the reserved default index 0.
        let mut doc2 = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            ..Default::default()
        };
        doc2.sections.push(Section {
            blocks: vec![Block::Paragraph(Paragraph {
                para_ref: Some("99".into()),
                runs: vec![Run {
                    char_ref: Some("99".into()),
                    content: vec![Inline::Text("x".into())],
                    ..Default::default()
                }],
                ..Default::default()
            })],
            ..Default::default()
        });
        resolve_shape_pools(&mut doc2);
        let Block::Paragraph(p) = &doc2.sections[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(p.para_shape, 0, "absent paraPrIDRef → default");
        assert_eq!(p.runs[0].char_shape, 0, "absent charPrIDRef → default");
    }

    /// #542 PR-2 — 글상자 본문 문단(묶음 개체 멤버의 것도)도 paraPr · charPr 참조가 풀린다 — 그려지게 되었으니
    /// 기본 모양(0)이면 글자 크기 · 정렬을 잃는다. 본문 문단이 다 정해진 뒤에 돌아서, 글상자에서만 쓰는 id 는
    /// 뒤에 붙고 본문 문단의 번호는 글상자가 없을 때와 같다.
    #[test]
    fn text_box_bodies_resolve_their_shapes_after_the_body() {
        let rect = |para: u32, chr: u32| {
            format!(
                concat!(
                    r#"<hp:rect id="9"><hp:sz width="9000" height="3000"/><hp:pos treatAsChar="1"/>"#,
                    r#"<hp:drawText><hp:subList vertAlign="CENTER"><hp:p paraPrIDRef="{}"><hp:run charPrIDRef="{}">"#,
                    r#"<hp:t>상자</hp:t></hp:run></hp:p></hp:subList></hp:drawText></hp:rect>"#
                ),
                para, chr
            )
        };
        let xml = format!(
            concat!(
                r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p paraPrIDRef="0"><hp:run charPrIDRef="0">{}<hp:t/></hp:run></hp:p>"#,
                r#"<hp:p paraPrIDRef="3"><hp:run charPrIDRef="5"><hp:container id="1"><hp:sz width="9000" height="3000"/>"#,
                r#"<hp:pos treatAsChar="1"/>{}</hp:container><hp:t>본문</hp:t></hp:run></hp:p></hs:sec>"#
            ),
            rect(7, 8),
            rect(3, 5)
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let styled = |h| CharShape {
            height: h,
            ..Default::default()
        };
        let centered = ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        };
        let mut doc = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            ..Default::default()
        };
        for (id, h) in [(0, 1000), (5, 1400), (8, 3000)] {
            doc.header_pools.char.insert(id, styled(h));
        }
        doc.header_pools.para.insert(0, ParaShape::default());
        doc.header_pools.para.insert(3, ParaShape::default());
        doc.header_pools.para.insert(7, centered.clone());
        doc.sections.push(Section {
            blocks,
            ..Default::default()
        });
        resolve_shape_pools(&mut doc);

        let paragraph = |b: &Block| match b {
            Block::Paragraph(p) => p.clone(),
            _ => panic!("paragraph"),
        };
        let first = paragraph(&doc.sections[0].blocks[0]);
        let second = paragraph(&doc.sections[0].blocks[1]);
        // 본문 문단의 번호: 글상자가 없을 때와 같다(0 → 1 · 3/5 → 2).
        assert_eq!((first.para_shape, first.runs[0].char_shape), (1, 1));
        assert_eq!((second.para_shape, second.runs[0].char_shape), (2, 2));
        // 글상자 본문: 첫 rect 의 7/8 은 뒤에 붙고, 묶음 개체 멤버의 3/5 는 본문 것과 같은 번호다.
        let body = |p: &Paragraph| {
            let shape = shapes_of(p)[0].clone();
            let shape = if shape.kind == ShapeKind::Container {
                shape.children[0].clone()
            } else {
                shape
            };
            paragraph(&shape.text_box.expect("글상자").body[0])
        };
        let a = body(&first);
        assert_eq!(doc.para_shapes[a.para_shape], centered);
        assert_eq!(doc.char_shapes[a.runs[0].char_shape].height, 3000);
        assert!(
            a.para_shape > 2 && a.runs[0].char_shape > 2,
            "글상자에서만 쓰는 id 는 뒤에 붙는다"
        );
        let b = body(&second);
        assert_eq!((b.para_shape, b.runs[0].char_shape), (2, 2));
    }

    /// Batch A end-to-end (#196): opening a real HWPX now interns MULTIPLE distinct char shapes off
    /// the pool (sizes/colors), and at least one run points at a non-default shape — the render-side
    /// fix for "all text is 10pt black".
    #[test]
    fn resolve_end_to_end_interns_multiple_char_shapes() {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpx/FormattingShowcase.hwpx"
        );
        let doc = parse_semantic(&std::fs::read(p).unwrap()).unwrap();
        // Index 0 stays the reserved default; real pool shapes interned above it.
        assert!(doc.char_shapes[0].is_default());
        assert!(
            doc.char_shapes.len() > 1,
            "pool char shapes interned: {}",
            doc.char_shapes.len()
        );
        let non_default_runs = doc.sections[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(pp) => Some(pp),
                _ => None,
            })
            .flat_map(|pp| &pp.runs)
            .filter(|r| r.char_shape != 0)
            .count();
        assert!(
            non_default_runs > 0,
            "at least one run resolved to a non-default char shape"
        );
        // The interned shapes carry real variety (more than one distinct non-default size/color).
        let distinct_heights: std::collections::BTreeSet<i32> =
            doc.char_shapes.iter().map(|c| c.height).collect();
        assert!(
            distinct_heights.len() > 1,
            "multiple distinct font heights interned: {distinct_heights:?}"
        );
    }

    /// Batch C (#196): per-`<hp:cellSz>` widths build NON-EQUAL `col_widths` (was: equal split) — the
    /// root cause of wrong column proportions on the HWPX render.
    #[test]
    fn table_col_widths_from_cellsz_are_nonequal() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc><hp:tc><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="3000" height="800"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let t = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        assert_eq!(t.col_widths, vec![1000, 3000], "real per-column widths");
        // No `noAdjust` → auto-fit: `row_heights` stays CONTENT-DRIVEN (empty) so the round-trip codec
        // is untouched — but the stored cellSz floor is RETAINED in `stored_row_heights` (render-IR) so
        // the app can offer the faithful(=floor)/레이아웃 정리(=content-fit) toggle.
        assert!(
            t.row_heights.is_empty(),
            "auto-fit table → row_heights content-driven (round-trip codec unchanged)"
        );
        assert_eq!(
            t.stored_row_heights,
            vec![800],
            "auto-fit table RETAINS the stored cellSz floor for the faithful-render toggle"
        );
    }

    /// A FIXED table (`noAdjust="1"`) DOES apply the `<hp:cellSz height>` floor (row height is
    /// author-set, not auto-fit) — the gate must keep that path working.
    #[test]
    fn table_noadjust_fixed_applies_row_height_floor() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2" noAdjust="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc><hp:tc><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="3000" height="800"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let t = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        assert_eq!(t.col_widths, vec![1000, 3000]);
        assert_eq!(
            t.row_heights,
            vec![800],
            "fixed table keeps the cellSz height floor"
        );
        // `<hp:tbl noAdjust="1">` 표식은 왕복 직렬화 및 행 높이 편집 판별용으로 보존한다
        // (#613: 저장 줄 범위가 없는 HWPX 표는 조판에서 선언 높이를 바닥값으로 사용).
        assert!(t.fixed_row_heights, "noAdjust=1 → 고정 행 높이 표시");
    }

    /// 이슈 080 — `<hp:p pageBreak="1">`(쪽 나누기 앞에서)은 문단 PER-INSTANCE 속성이라 공유
    /// `paraPr` 로는 표현할 수 없다. 안 읽으면 정부 양식류의 장/절 개쪽이 통째로 사라진다.
    #[test]
    fn paragraph_page_break_attribute_is_captured() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" pageBreak="0"><hp:run><hp:t>첫 쪽</hp:t></hp:run></hp:p><hp:p id="2" pageBreak="1"><hp:run><hp:t>새 쪽</hp:t></hp:run></hp:p><hp:p id="3"><hp:run><hp:t>속성 없음</hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let flags: Vec<bool> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p.page_break_before),
                _ => None,
            })
            .collect();
        assert_eq!(flags, vec![false, true, false]);
    }

    /// #645 · #659 — 칸 안 문단은 한컴 저장 줄(글 시작 · 가로/세로 상자 · 줄 간격)을 싣는다. 글만 든 문단만 — 탭 ·
    /// 개체가 든 문단과 본문 문단은 싣지 않는다(`textpos` 가 글자 번호가 아니거나 · 본문은 이 규칙 밖).
    #[test]
    fn cell_paragraphs_carry_hangul_stored_lines_only_when_plain_text() {
        let seg = |pos: u32, size: i32| {
            format!(
                r#"<hp:lineseg textpos="{pos}" vertpos="0" vertsize="1000" spacing="300" horzpos="0" horzsize="{size}"/>"#
            )
        };
        let cell_para = |body: &str, segs: &str| {
            format!(
                r#"<hp:p><hp:run><hp:t>{body}</hp:t></hp:run><hp:linesegarray>{segs}</hp:linesegarray></hp:p>"#
            )
        };
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1" noAdjust="1"><hp:tr><hp:tc><hp:subList>{}{}{}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="8000" height="1500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p>{}</hs:sec>"#,
            cell_para("가나다라마바", &(seg(0, 5000) + &seg(4, 5000))),
            cell_para("가<hp:tab/>나", &seg(0, 5000)),
            cell_para("가<hp:fwSpace/>나", &seg(0, 5000)),
            cell_para("본문", &seg(0, 9000)),
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let table = blocks
            .iter()
            .find_map(|block| match block {
                Block::Table(table) => Some(table),
                _ => None,
            })
            .expect("table");
        let lines: Vec<&[StoredLine]> = table.cells[0]
            .blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph(p) => p.stored_lines.as_slice(),
                Block::Table(_) => panic!("paragraphs only"),
            })
            .collect();
        assert_eq!(
            lines[0],
            [
                StoredLine {
                    text_pos: 0,
                    horz_pos: 0,
                    horz_size: 5000,
                    vertical_pos: 0,
                    vertical_size: 1000,
                    spacing: 300,
                },
                StoredLine {
                    text_pos: 4,
                    horz_pos: 0,
                    horz_size: 5000,
                    vertical_pos: 0,
                    vertical_size: 1000,
                    spacing: 300,
                }
            ]
        );
        assert!(lines[1].is_empty(), "탭이 든 문단");
        assert_eq!(lines[2].len(), 1, "전각 공백은 한 글자로 센다");
        let body: Vec<&Paragraph> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .collect();
        assert!(!body.is_empty());
        assert!(
            body.iter().all(|p| p.stored_lines.is_empty()),
            "본문 · 표 호스트 문단은 싣지 않는다"
        );
    }

    #[test]
    fn table_cell_page_break_is_captured_for_render_flow_only() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1" pageBreak="CELL" repeatHeader="1" noAdjust="0"><hp:tr><hp:tc header="1"><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run><hp:linesegarray><hp:lineseg vertpos="100"/><hp:lineseg vertpos="0"/></hp:linesegarray></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let table = blocks
            .iter()
            .find_map(|block| match block {
                Block::Table(table) => Some(table),
                _ => None,
            })
            .expect("table");
        assert!(table.split_over_tall_cells);
        assert!(table.repeat_first_row);
        assert_eq!(table.cells[0].source_page_segments, 2);

        let none = xml.replace("pageBreak=\"CELL\"", "pageBreak=\"NONE\"");
        let mut blocks = Vec::new();
        parse_section(&none, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let table = blocks
            .iter()
            .find_map(|block| match block {
                Block::Table(table) => Some(table),
                _ => None,
            })
            .expect("table");
        assert!(!table.split_over_tall_cells);
        assert!(
            table.repeat_first_row,
            "repeat header is independent of split mode"
        );
    }

    /// OWPML `repeatHeader` repeats the 제목 행 — rows of 제목 셀 (`<hp:tc header>`). A table that asks for it
    /// while its first row has no title cell repeats nothing (Hangul), so the first row must not be redrawn
    /// on a continuation page. Both attributes take `1`/`true` (`0`/`false`) like the other OWPML flags.
    #[test]
    fn repeat_header_needs_a_title_cell_in_the_first_row() {
        // rows: per row, the `header` attribute of each of its two cells ("" = absent)
        let table_of = |repeat: &str, rows: [[&str; 2]; 2]| {
            let tr = |r: usize| {
                (0..2)
                    .map(|c| {
                        let h = rows[r][c];
                        let h = if h.is_empty() { String::new() } else { format!(r#" header="{h}""#) };
                        format!(
                            r#"<hp:tc{h}><hp:subList><hp:p><hp:run><hp:t>{r}{c}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc>"#
                        )
                    })
                    .collect::<String>()
            };
            let xml = format!(
                r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="2" colCnt="2" pageBreak="CELL" repeatHeader="{repeat}" noAdjust="0"><hp:tr>{}</hp:tr><hp:tr>{}</hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#,
                tr(0),
                tr(1)
            );
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            blocks
                .into_iter()
                .find_map(|block| match block {
                    Block::Table(table) => Some(table),
                    _ => None,
                })
                .expect("table")
        };
        let t = table_of("1", [["1", "1"], ["0", "0"]]);
        assert!(t.title_cells_known && t.repeat_first_row && t.repeats_first_row());
        let headers = |t: &Table| {
            let mut cells: Vec<_> = t.cells.iter().map(|c| (c.row, c.col, c.header)).collect();
            cells.sort();
            cells
        };
        assert_eq!(
            headers(&t),
            [(0, 0, true), (0, 1, true), (1, 0, false), (1, 1, false)]
        );
        // `true` / `false` spellings
        let t = table_of("true", [["true", "false"], ["", ""]]);
        assert!(t.repeat_first_row && t.repeats_first_row());
        assert_eq!(headers(&t)[..2], [(0, 0, true), (0, 1, false)]);
        // one of the first row's two cells is a title cell — the row repeats (rhwp: any)
        assert!(table_of("1", [["0", "1"], ["0", "0"]]).repeats_first_row());
        // no title cell in the first row — the property stays, nothing repeats
        for row0 in [["0", "0"], ["", ""], ["false", "false"]] {
            let t = table_of("1", [row0, ["0", "0"]]);
            assert!(t.repeat_first_row, "the table property as written");
            assert!(!t.repeats_first_row(), "{row0:?}");
        }
        assert!(
            !table_of("1", [["0", "0"], ["1", "1"]]).repeats_first_row(),
            "a title cell below the first row does not make the first row repeat"
        );
        // the property off — title cells alone repeat nothing
        for off in ["0", "false"] {
            let t = table_of(off, [["1", "1"], ["0", "0"]]);
            assert!(!t.repeat_first_row && !t.repeats_first_row());
        }
    }

    /// 표만 품은 호스트 문단의 `pageBreak="1"` 도 그대로 실린다. 우리 블록 순서는 `[Table, 앵커]`
    /// 라 이 플래그를 표 **앞**으로 옮기는 보정은 조판 3경로가 공유하는
    /// `hwp_typeset::section_page_breaks` 가 한다 — 파서는 순서/스팬을 건드리지 않는다(왕복 해자).
    #[test]
    fn table_host_anchor_carries_its_page_break() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run><hp:t>앞</hp:t></hp:run></hp:p><hp:p id="2" pageBreak="1"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl><hp:t></hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        // 순서 확인 — 표가 먼저, 호스트 앵커가 뒤(왕복 해자의 전제).
        assert!(matches!(blocks[1], Block::Table(_)));
        let Block::Paragraph(anchor) = &blocks[2] else {
            panic!("호스트 앵커");
        };
        assert!(anchor.is_table_anchor && anchor.page_break_before);
        // 앵커의 `<hp:p>` 스팬이 표의 `<hp:tbl>` 스팬을 감싼다 = 조판이 소유 관계를 판정하는 근거.
        let Block::Table(t) = &blocks[1] else {
            unreachable!()
        };
        let (ps, pe) = anchor.source.as_ref().expect("스팬").span;
        let (ts, te) = t.src_span.expect("표 스팬");
        assert!(ps < ts && te <= pe, "표 스팬이 호스트 문단 스팬 안에 있다");
    }

    /// Batch C: a cell resolves its `borderFillIDRef` against the border pool → per-edge borders,
    /// background shade, and the `has_border` flag (the SAME fields the .hwp lift fills).
    #[test]
    fn cell_resolves_borders_and_shade_from_pool() {
        let edge = CellEdge {
            color: Color::from_hex("#000000").unwrap(),
            style: LineStyle::Solid,
            width_px: 0.5,
        };
        let mut borders = std::collections::BTreeMap::new();
        borders.insert(
            5u64,
            BorderFillDef {
                borders: [Some(edge); 4],
                shade: Some(Color::from_hex("#D8D8D8").unwrap()),
                has_border: true,
                ..Default::default()
            },
        );
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1" borderFillIDRef="2"><hp:tr><hp:tc borderFillIDRef="5"><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &borders).unwrap();
        let t = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        let c = &t.cells[0];
        assert!(
            c.has_edge_borders(),
            "per-edge borders lifted from the pool"
        );
        assert!(c.has_border);
        assert_eq!(c.shade_color, Some(Color::from_hex("#D8D8D8").unwrap()));
    }

    /// An all-NONE `BorderFillDef` (the border-stripped-conversion fingerprint) — every edge resolves
    /// as `Some(LineStyle::None)`, `has_border=false` — exactly what `parse_border_fill` yields for a
    /// 독스헌터-style stripped cell.
    fn all_none_fill() -> BorderFillDef {
        let none_edge = CellEdge {
            color: Color::from_hex("#000000").unwrap(),
            style: LineStyle::None,
            width_px: 0.5,
        };
        BorderFillDef {
            borders: [Some(none_edge); 4],
            ..Default::default()
        }
    }

    fn find_table(blocks: &[Block]) -> &Table {
        blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table")
    }

    /// A one-row table saved lower than its cell was lowered at the foot of a page — unless its text ran on to the next
    /// (the stored lines start over) or it stands in a line (글자처럼 취급).
    #[test]
    fn a_one_row_table_saved_lower_than_its_cell_was_lowered_at_the_page_foot() {
        let drawn = |object: i32, inline: u8, second_line: i32| {
            let xml = format!(
                r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1" textWrap="TOP_AND_BOTTOM"><hp:sz width="1000" height="{object}"/><hp:pos treatAsChar="{inline}" vertRelTo="PARA" vertOffset="0"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>AB</hp:t></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="100"/><hp:lineseg textpos="1" vertpos="{second_line}" vertsize="100"/></hp:linesegarray></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="900"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#
            );
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            find_table(&blocks).page_foot_height
        };
        assert_eq!(drawn(700, 0, 160), Some(700));
        assert_eq!(drawn(900, 0, 160), None, "at its row's height");
        assert_eq!(drawn(700, 1, 160), None, "in a line");
        assert_eq!(drawn(700, 0, 0), None, "ran on to the next page");
    }

    /// BORDER RECOVERY: a table whose cells ALL reference an all-NONE borderFill (the stripped-
    /// conversion fingerprint) gets 한글's default thin grid synthesized on every active cell.
    #[test]
    fn stripped_table_gets_recovered_default_borders() {
        let mut borders = std::collections::BTreeMap::new();
        borders.insert(1u64, all_none_fill());
        // A 1×2 grid — both cells reference the all-NONE fill.
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2" borderFillIDRef="1"><hp:tr><hp:tc borderFillIDRef="1"><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc><hp:tc borderFillIDRef="1"><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &borders).unwrap();
        let t = find_table(&blocks);
        assert_eq!(t.cells.len(), 2);
        for c in &t.cells {
            assert!(c.has_border, "recovered cell flags has_border");
            assert!(c.has_edge_borders(), "recovered cell draws per-edge grid");
            for e in c.borders.iter() {
                let e = e.expect("all 4 edges set");
                assert_eq!(e.style, LineStyle::Solid, "solid recovered edge");
                assert_eq!(e.color, Color::from_hex("#000000").unwrap());
                assert_eq!(e.width_px, RECOVERED_BORDER_WIDTH_PX);
            }
        }
    }

    /// BORDER RECOVERY negative case: a table with ANY real border edge (even one cell) is a genuine
    /// design and is left 100% untouched — the borderless sibling KEEPS its all-NONE edges (no grid
    /// fabricated). Also proves a lone borderless cell (a frame/spacer) is never "recovered".
    #[test]
    fn table_with_a_real_border_edge_is_left_untouched() {
        let real_edge = CellEdge {
            color: Color::from_hex("#000000").unwrap(),
            style: LineStyle::Solid,
            width_px: 0.5,
        };
        let mut borders = std::collections::BTreeMap::new();
        borders.insert(1u64, all_none_fill()); // borderless
        borders.insert(
            2u64,
            BorderFillDef {
                borders: [Some(real_edge); 4],
                has_border: true,
                ..Default::default()
            },
        ); // genuine border
           // Cell A = borderless (bf 1), cell B = real border (bf 2) → the table is a genuine design.
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2" borderFillIDRef="1"><hp:tr><hp:tc borderFillIDRef="1"><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc><hp:tc borderFillIDRef="2"><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &borders).unwrap();
        let t = find_table(&blocks);
        // Cell A stays borderless — NOT synthesized to a solid grid.
        let a = &t.cells[0];
        assert!(!a.has_border, "borderless cell untouched");
        assert_eq!(
            a.borders[0].expect("edge resolved").style,
            LineStyle::None,
            "borderless sibling keeps its NONE edge (no fabricated grid)"
        );
        // Cell B keeps its genuine border.
        assert!(t.cells[1].has_border);
    }

    /// ROUND-TRIP MOAT: an UNEDITED stripped table renders with recovered borders BUT re-serializes
    /// with its ORIGINAL all-NONE borderFills — the synthesized border lives only in the render IR and
    /// is NEVER written back (no fabricated borders on save).
    #[test]
    fn stripped_table_roundtrips_with_original_none_borders() {
        // header.xml carries a single all-NONE borderFill (id=1) — the stripped fingerprint.
        let header = concat!(
            r#"<hh:head><hh:refList><hh:borderFills itemCnt="1">"#,
            r##"<hh:borderFill id="1"><hh:slash type="NONE"/><hh:backSlash type="NONE"/><hh:leftBorder type="NONE" width="0.1 mm" color="#000000"/><hh:rightBorder type="NONE" width="0.1 mm" color="#000000"/><hh:topBorder type="NONE" width="0.1 mm" color="#000000"/><hh:bottomBorder type="NONE" width="0.1 mm" color="#000000"/><hh:diagonal type="NONE" width="0.1 mm" color="#000000"/></hh:borderFill>"##,
            r#"</hh:borderFills></hh:refList></hh:head>"#,
        );
        let section = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="2" borderFillIDRef="1"><hp:tr><hp:tc borderFillIDRef="1"><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc><hp:tc borderFillIDRef="1"><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="1" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#;
        let hpf = r#"<opf:package xmlns:opf="opf"><opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/><opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/></opf:manifest></opf:package>"#;
        let bytes = build_test_hwpx(&[
            ("mimetype", b"application/hwp+zip"),
            ("Contents/header.xml", header.as_bytes()),
            ("Contents/section0.xml", section.as_bytes()),
            ("Contents/content.hpf", hpf.as_bytes()),
        ]);

        // RENDER IR: recovery fired (the table draws a grid).
        let doc = parse_semantic(&bytes).expect("parse stripped hwpx");
        let t = find_table(&doc.sections[0].blocks);
        assert!(t.cells.iter().all(|c| c.has_border), "recovered for render");
        assert!(t.cells[0].borders[0].unwrap().style == LineStyle::Solid);
        assert!(!doc.any_dirty(), "recovery does not dirty the doc");

        // SAVE: the UNEDITED doc re-serializes with the ORIGINAL all-NONE borderFill — no fabrication.
        let out = crate::serialize::serialize(&doc).expect("serialize");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
        let read_part = |z: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str| -> String {
            use std::io::Read;
            let mut s = String::new();
            z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let header_out = read_part(&mut z, "Contents/header.xml");
        assert_eq!(header_out, header, "header.xml re-emitted byte-verbatim");
        assert!(
            header_out.contains(r#"type="NONE""#) && !header_out.contains(r#"type="SOLID""#),
            "saved borderFill stays all-NONE — no fabricated border"
        );
        let section_out = read_part(&mut z, "Contents/section0.xml");
        assert_eq!(section_out, section, "section re-emitted byte-verbatim");
        assert!(
            section_out.contains(r#"borderFillIDRef="1""#),
            "cells still reference the original NONE borderFill"
        );
    }

    /// Batch D: an `<hp:pic>` produces an `Inline::Image` carrying the binary ref + display size.
    #[test]
    fn pic_parses_into_inline_image() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run><hp:pic><hp:sz width="17340" height="12960"/><hc:img binaryItemIDRef="image1"/></hp:pic><hp:t></hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let img = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .flat_map(|p| &p.runs)
            .flat_map(|r| &r.content)
            .find_map(|i| match i {
                Inline::Image(im) => Some(im),
                _ => None,
            })
            .expect("pic → Inline::Image");
        assert_eq!(img.bin_ref, "image1");
        assert_eq!((img.width, img.height), (17340, 12960));
    }

    /// Batch D end-to-end: parsing a package resolves a `<hp:pic>`'s `binaryItemIDRef` → its embedded
    /// bytes in `doc.bin_data` (via the `content.hpf` `<opf:item>` manifest), so the renderer can
    /// embed the real photo. Round-trip moat: serializing the UNEDITED doc re-injects NO duplicate
    /// image part (the source part rides along verbatim).
    #[test]
    fn pic_resolves_bin_data_end_to_end() {
        let png: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let section = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:pic><hp:sz width="500" height="400"/><hc:img binaryItemIDRef="image1"/></hp:pic><hp:t></hp:t></hp:run></hp:p></hs:sec>"#;
        let hpf = r#"<opf:package xmlns:opf="opf"><opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/><opf:item id="image1" href="BinData/image1.png" media-type="image/png" isEmbeded="1"/></opf:manifest></opf:package>"#;
        let bytes = build_test_hwpx(&[
            ("mimetype", b"application/hwp+zip"),
            ("Contents/header.xml", b"<hh:head></hh:head>"),
            ("Contents/section0.xml", section.as_bytes()),
            ("Contents/content.hpf", hpf.as_bytes()),
            ("BinData/image1.png", png),
        ]);
        let doc = parse_semantic(&bytes).expect("parse test hwpx");
        assert_eq!(doc.bin_data.len(), 1, "one embedded image resolved");
        assert_eq!(doc.bin_data[0].bin_ref, "image1");
        assert_eq!(doc.bin_data[0].kind, "png");
        assert_eq!(doc.bin_data[0].bytes, png);

        // Round-trip: an UNEDITED image doc re-serializes without duplicating the BinData part.
        let out = crate::serialize::serialize(&doc).expect("serialize");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
        let img_parts = (0..z.len())
            .filter(|&i| z.by_index(i).unwrap().name().contains("image1.png"))
            .count();
        assert_eq!(img_parts, 1, "no duplicate BinData part on round-trip");
    }

    /// 본문 텍스트(섹션 루트 블록만) — 머리말/각주가 새면 여기 나타난다.
    fn body_text(blocks: &[Block]) -> String {
        let mut s = SemanticDoc::default();
        s.sections.push(Section {
            blocks: blocks.to_vec(),
            ..Default::default()
        });
        s.plain_text()
    }

    /// 회귀 잠금(3단계): 표의 세로 회계 두 축을 **함께** 잠근다 — `<hp:outMargin>` 이 표의
    /// 바깥 여백으로 읽히고, 표만 품은 빈 호스트 문단이 `is_table_anchor` 로 표시되는 것.
    /// 둘은 부호가 반대인 상쇄 오차라 한쪽만 되돌리면 쪽수가 깨진다(parse.rs 주석 참조).
    #[test]
    fn table_outer_margin_and_anchor_flag_are_both_read() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1"><hp:outMargin left="283" right="284" top="285" bottom="286"/><hp:inMargin left="510" right="510" top="141" bottom="141"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl><hp:t></hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();

        let t = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("표");
        assert_eq!(
            (
                t.outer_margin_left,
                t.outer_margin_right,
                t.outer_margin_top,
                t.outer_margin_bottom
            ),
            (283, 284, 285, 286),
            "<hp:outMargin> 이 버려졌다"
        );
        // 표 기본 셀 패딩(<hp:inMargin>)은 그대로 — outMargin 을 덮어쓰지 않았는지 확인.
        assert_eq!(t.padding, Some([510, 510, 141, 141]));

        let anchor = blocks
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .expect("호스트 문단");
        assert!(
            anchor.is_table_anchor,
            "표만 품은 빈 문단은 표 앵커 = 줄을 예약하지 않는다"
        );
    }

    #[test]
    fn two_hwpx_table_hosts_keep_only_their_explicit_margin_evidence() {
        let cell = |text: &str| {
            format!(
                r#"<hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>{text}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr>"#
            )
        };
        let table = |id: usize, top: i32, bottom: i32| {
            format!(
                r#"<hp:p id="{id}"><hp:run><hp:tbl rowCnt="1" colCnt="1"><hp:outMargin left="0" right="0" top="{top}" bottom="{bottom}"/>{}</hp:tbl><hp:t></hp:t></hp:run></hp:p>"#,
                cell("셀")
            )
        };
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{}{}</hs:sec>"#,
            table(1, 100, 200),
            table(2, 300, 400),
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();

        let tables: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Table(table) => Some((
                    table.outer_margin_top,
                    table.outer_margin_bottom,
                    table.source_anchor_spacing_after,
                )),
                Block::Paragraph(_) => None,
            })
            .collect();
        let anchors: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => Some((
                    paragraph.is_table_anchor,
                    paragraph.source_line_metrics.len(),
                )),
                Block::Table(_) => None,
            })
            .collect();
        assert_eq!(tables, vec![(100, 200, 0), (300, 400, 0)]);
        assert_eq!(anchors, vec![(true, 0), (true, 0)]);
    }

    /// #643 — 본문 표를 제 줄에 싣는(글자처럼 취급) 빈 호스트 문단의 저장 줄 간격은 표 뒤 간격(`source_anchor_spacing_after`)이
    /// 된다 — 한컴은 그 다음 블록을 `vertpos + vertsize + spacing` 에 놓는다. 위아래 배치 표 · 저장 줄 없음 · 간격 0 · 칸 안
    /// 호스트(칸 규칙 #613 이 따로 센다)는 0 이다.
    #[test]
    fn an_inline_table_host_carries_its_stored_line_spacing_after_the_table() {
        let cell = |inner: &str| {
            format!(
                r#"<hp:tr><hp:tc><hp:subList>{inner}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr>"#
            )
        };
        let text = r#"<hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p>"#;
        let host = |tac: u8, seg: &str, inner: &str| {
            format!(
                r#"<hp:p id="1"><hp:run><hp:tbl rowCnt="1" colCnt="1" textWrap="TOP_AND_BOTTOM"><hp:pos treatAsChar="{tac}"/><hp:outMargin left="0" right="0" top="141" bottom="141"/>{}</hp:tbl><hp:t/></hp:run>{seg}</hp:p>"#,
                cell(inner)
            )
        };
        let seg = |spacing: i32| {
            format!(
                r#"<hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="782" textheight="782" baseline="665" spacing="{spacing}" horzpos="0" horzsize="48188" flags="393216"/></hp:linesegarray>"#
            )
        };
        let spacing_after = |xml: String| -> Vec<i32> {
            let xml = format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{xml}</hs:sec>"#);
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            let mut out = Vec::new();
            fn walk(blocks: &[Block], out: &mut Vec<i32>) {
                for b in blocks {
                    if let Block::Table(t) = b {
                        out.push(t.source_anchor_spacing_after);
                        for c in &t.cells {
                            walk(&c.blocks, out);
                        }
                    }
                }
            }
            walk(&blocks, &mut out);
            out
        };
        assert_eq!(
            spacing_after(host(1, &seg(960), text)),
            vec![960],
            "글자처럼 취급"
        );
        assert_eq!(
            spacing_after(host(0, &seg(452), text)),
            vec![0],
            "위아래 배치"
        );
        assert_eq!(spacing_after(host(1, "", text)), vec![0], "저장 줄 없음");
        // #647 — 저장 줄이 있었는지 남긴다(없으면 조판이 문단 모양으로 셈한다).
        let stored = |xml: String| {
            let xml = format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{xml}</hs:sec>"#);
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some((t.in_host_line, t.host_line_stored)),
                    Block::Paragraph(_) => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(stored(host(1, &seg(0), text)), vec![(true, true)]);
        assert_eq!(stored(host(1, "", text)), vec![(true, false)]);
        assert_eq!(stored(host(0, &seg(452), text)), vec![(false, false)]);
        assert_eq!(spacing_after(host(1, &seg(0), text)), vec![0], "간격 0");
        // #647 — 비율 100 % 아래 호스트 줄의 음수 간격도 싣는다(한컴은 다음 블록을 표 아래 여백 안에서 시작한다).
        assert_eq!(
            spacing_after(host(1, &seg(-600), text)),
            vec![-600],
            "음수 간격"
        );
        // 칸 안 호스트의 간격은 칸 규칙(#613)이 글자 크기로 센다 — 안쪽 표는 0, 바깥 표만 제 호스트 간격을 싣는다.
        let nested = host(1, &seg(600), "");
        let nested = host(1, &seg(960), &nested);
        assert_eq!(spacing_after(nested), vec![960, 0]);
    }

    /// #647 — 한 문단에 글자처럼 취급 표가 둘 이상이면 둘째부터 `shares_host_line`. 문단이 다르거나 떠 있는 표 · 칸 안은 아니다.
    #[test]
    fn inline_tables_in_one_paragraph_share_the_host_line() {
        let tbl = |tac: u8| {
            format!(
                r#"<hp:tbl rowCnt="1" colCnt="1"><hp:pos treatAsChar="{tac}"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl>"#
            )
        };
        let shares = |paras: &[String]| {
            let body: String = paras
                .iter()
                .map(|inner| format!(r#"<hp:p><hp:run>{inner}</hp:run></hp:p>"#))
                .collect();
            let xml = format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{body}</hs:sec>"#);
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some(t.shares_host_line),
                    Block::Paragraph(_) => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shares(&[format!("{}{}{}", tbl(1), tbl(1), tbl(1))]),
            vec![false, true, true]
        );
        assert_eq!(shares(&[tbl(1), tbl(1)]), vec![false, false], "문단이 다름");
        assert_eq!(
            shares(&[format!("{}{}", tbl(0), tbl(1))]),
            vec![false, false],
            "앞 표가 줄에 실리지 않음"
        );
        // 칸 안 문단의 표들은 본문 호스트 줄이 아니다(바깥 표 · 안쪽 표 모두 false).
        let in_cell = format!(
            r#"<hp:tbl rowCnt="1" colCnt="1"><hp:pos treatAsChar="1"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run>{}{}</hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="5000" height="500"/></hp:tc></hp:tr></hp:tbl>"#,
            tbl(1),
            tbl(1)
        );
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run>{in_cell}</hp:run></hp:p></hs:sec>"#
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let Some(Block::Table(outer)) = blocks.first() else {
            panic!("바깥 표")
        };
        assert!(outer.in_host_line && !outer.shares_host_line);
        let inner: Vec<(bool, bool)> = outer.cells[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Table(t) => Some((t.in_host_line, t.shares_host_line)),
                Block::Paragraph(_) => None,
            })
            .collect();
        assert_eq!(inner, vec![(false, false), (false, false)], "칸 안");

        // 표 사이 글(빈칸)은 뒤 표에 실린다 — 런이 나뉘어도 앞 표가 닫힌 뒤부터 센다.
        let leads = |inner: String| {
            let xml = format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p>{inner}</hp:p></hs:sec>"#);
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some(t.host_line_lead.clone()),
                    Block::Paragraph(_) => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            leads(format!(
                r#"<hp:run><hp:t> </hp:t>{}<hp:t>  </hp:t></hp:run><hp:run><hp:t> </hp:t>{}<hp:t> </hp:t>{}</hp:run>"#,
                tbl(1),
                tbl(1),
                tbl(1)
            )),
            vec![String::new(), "   ".to_string(), " ".to_string()],
            "첫 표 앞 글은 싣지 않는다(나란한 줄의 사이만)"
        );
        assert_eq!(
            leads(format!(r#"<hp:run>{}{}</hp:run>"#, tbl(1), tbl(1))),
            vec![String::new(), String::new()]
        );
        // 두 표 사이가 강제 줄바꿈이면 뒤 표는 다음 줄이라 줄을 함께 쓰지 않는다.
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run>{}<hp:lineBreak/>{}</hp:run></hp:p></hs:sec>"#,
            tbl(1),
            tbl(1)
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let shares: Vec<(bool, String)> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Table(t) => Some((t.shares_host_line, t.host_line_lead.clone())),
                Block::Paragraph(_) => None,
            })
            .collect();
        assert_eq!(
            shares,
            vec![(false, String::new()), (false, String::new())],
            "줄바꿈 사이 두 표"
        );
    }

    /// 표를 품었어도 **보이는 텍스트가 있으면** 앵커가 아니다 — 그 줄은 실제로 조판돼야 한다.
    #[test]
    fn table_host_paragraph_with_text_is_not_an_anchor() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0"><hp:t>표 옆 글자</hp:t><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p><hp:p id="2"><hp:run><hp:t>빈 줄 아님</hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let hosts: Vec<&Paragraph> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .collect();
        assert!(
            !hosts[0].is_table_anchor,
            "텍스트가 있는 표 호스트 문단은 앵커가 아니다"
        );
        assert!(
            !hosts[1].is_table_anchor,
            "표를 안 품은 문단은 앵커가 아니다"
        );
    }

    fn numbered_section(body: &str) -> (Vec<Block>, PageNumberFacts) {
        let xml = format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{body}</hs:sec>"#);
        let mut blocks = Vec::new();
        let numbering =
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        (blocks, numbering)
    }

    fn marks_of(blocks: &[Block]) -> Vec<Vec<PageNumberMark>> {
        blocks
            .iter()
            .map(|block| match block {
                Block::Paragraph(paragraph) => paragraph.page_number_marks.clone(),
                Block::Table(table) => table
                    .cells
                    .iter()
                    .flat_map(|cell| &cell.blocks)
                    .flat_map(|child| match child {
                        Block::Paragraph(paragraph) => paragraph.page_number_marks.clone(),
                        Block::Table(_) => Vec::new(),
                    })
                    .collect(),
            })
            .collect()
    }

    const FIRST: &str = r#"<hp:p><hp:run><hp:secPr><hp:startNum pageStartsOn="BOTH" page="0" pic="0" tbl="0" equation="0"/></hp:secPr><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"/></hp:ctrl></hp:run></hp:p>"#;

    /// S2 — 실물 꼴(쪽 번호 위치는 첫 문단, 새 번호는 본문 중간, 감추기는 표 칸 안)을 그대로 읽는다.
    #[test]
    fn page_number_controls_become_a_section_decoration_and_paragraph_marks() {
        let body = format!(
            r#"{FIRST}<hp:p><hp:run><hp:t>둘째</hp:t></hp:run></hp:p><hp:p><hp:run><hp:ctrl><hp:newNum num="1" numType="PAGE"/></hp:ctrl><hp:t>본문 시작</hp:t></hp:run></hp:p><hp:p><hp:run><hp:tbl rowCnt="2" colCnt="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>칸</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/></hp:tc></hp:tr><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:ctrl><hp:pageHiding hideHeader="0" hideFooter="0" hideMasterPage="0" hideBorder="0" hideFill="0" hidePageNum="1"/></hp:ctrl><hp:t>감춤</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="1"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p><hp:p><hp:run><hp:ctrl><hp:newNum num="3" numType="FOOTNOTE"/></hp:ctrl><hp:ctrl><hp:pageHiding hidePageNum="0" hideHeader="1"/></hp:ctrl><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"/></hp:ctrl></hp:run></hp:p>"#
        );
        let (blocks, numbering) = numbered_section(&body);
        let decoration = numbering
            .resolve(0)
            .unwrap()
            .expect("first section keeps its numbering");
        assert_eq!(decoration.position, PageNumberPosition::BottomCenter);
        assert_eq!(decoration.format, PageNumberFormat::Digit);
        assert_eq!(decoration.dash, Some('-'));
        assert_eq!(decoration.start.get(), 1);
        use PageNumberMark::{Hide, Restart, Show};
        let one = std::num::NonZeroU16::MIN;
        // 블록 순서: 첫 문단 · 둘째 · 새 번호 문단 · [표, 앵커] · 끝 문단(각주 번호 · 머리말만 감추기 ·
        // 같은 모양의 pageNum 반복 = Show 하나만).
        assert_eq!(
            marks_of(&blocks),
            vec![
                vec![Show],
                vec![],
                vec![Restart(one)],
                vec![Hide],
                vec![],
                vec![Show]
            ]
        );
        let Block::Table(table) = &blocks[3] else {
            panic!("table block");
        };
        assert_eq!(table.cells[1].row, 1, "the hiding mark sits in row 1");
    }

    /// 열고 닫는 꼴(`<hp:pageNum …></hp:pageNum>`)도 빈 요소 꼴과 같게 읽는다 — 다른 저장기가 그렇게 쓴다.
    #[test]
    fn open_and_close_page_number_elements_read_like_empty_ones() {
        let empty = r#"<hp:p><hp:run><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"/><hp:newNum num="3" numType="PAGE"/><hp:pageHiding hidePageNum="1"/></hp:ctrl><hp:t>가</hp:t></hp:run></hp:p>"#;
        let paired = r#"<hp:p><hp:run><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"></hp:pageNum><hp:newNum num="3" numType="PAGE"></hp:newNum><hp:pageHiding hidePageNum="1"></hp:pageHiding></hp:ctrl><hp:t>가</hp:t></hp:run></hp:p>"#;
        let (empty_blocks, empty_facts) = numbered_section(empty);
        let (paired_blocks, paired_facts) = numbered_section(paired);
        assert_eq!(
            marks_of(&paired_blocks),
            vec![vec![
                PageNumberMark::Show,
                PageNumberMark::Restart(std::num::NonZeroU16::new(3).unwrap()),
                PageNumberMark::Hide,
            ]]
        );
        assert_eq!(marks_of(&paired_blocks), marks_of(&empty_blocks));
        assert_eq!(paired_facts, empty_facts);
        assert!(paired_facts.resolve(0).unwrap().is_some());
    }

    /// 읽을 수 없거나 규칙을 확인하지 못한 꼴은 그 구역의 쪽 번호를 끄고 **이유를 남긴다** — 꼴마다 하나씩.
    #[test]
    fn unsupported_page_number_shapes_turn_the_section_off_with_a_reason() {
        use PageNumberOff::*;
        let outcome = |body: &str| numbered_section(body).1.resolve(0).map(|d| d.is_some());
        assert_eq!(outcome(FIRST), Ok(true));
        let page_num = |attrs: &str| {
            format!(r#"<hp:p><hp:run><hp:ctrl><hp:pageNum {attrs}/></hp:ctrl></hp:run></hp:p>"#)
        };
        let ok = page_num(r#"pos="BOTTOM_RIGHT" formatType="ROMAN_SMALL" sideChar="""#);
        assert_eq!(outcome(&ok), Ok(true));
        for (attrs, why) in [
            (r#"pos="SOMEWHERE" formatType="DIGIT""#, "unknown pos"),
            (r#"formatType="DIGIT""#, "missing pos"),
            (
                r#"pos="BOTTOM_CENTER" formatType="IDEOGRAPH""#,
                "unread format",
            ),
            (
                r#"pos="BOTTOM_CENTER" formatType="CIRCLED_DIGIT""#,
                "unconfirmed spelling",
            ),
            (r#"pos="BOTTOM_CENTER" sideChar="--""#, "two side chars"),
        ] {
            assert_eq!(outcome(&page_num(attrs)), Err(UnreadValue), "{why}");
        }
        let conflicting = format!(
            "{FIRST}{}",
            page_num(r#"pos="TOP_CENTER" formatType="DIGIT" sideChar="-""#)
        );
        assert_eq!(outcome(&conflicting), Err(ConflictingPositions));
        let zero = format!(
            r#"{FIRST}<hp:p><hp:run><hp:ctrl><hp:newNum num="0" numType="PAGE"/></hp:ctrl></hp:run></hp:p>"#
        );
        assert_eq!(outcome(&zero), Err(UnreadValue), "restart at zero");
        let in_footer = format!(
            r#"{FIRST}<hp:p><hp:run><hp:ctrl><hp:footer id="6" applyPageType="BOTH"><hp:subList><hp:p><hp:run><hp:ctrl><hp:pageHiding hidePageNum="1"/></hp:ctrl></hp:run></hp:p></hp:subList></hp:footer></hp:ctrl></hp:run></hp:p>"#
        );
        assert_eq!(outcome(&in_footer), Err(OutsideBody));
        let explicit_start = FIRST.replace(r#"page="0""#, r#"page="3""#);
        assert_eq!(outcome(&explicit_start), Err(NonzeroSectionStart));
        // 쪽 번호 제어가 없는 구역은 끈 것이 아니다 — 이유를 남기지 않는다.
        assert_eq!(
            outcome("<hp:p><hp:run><hp:t>본문</hp:t></hp:run></hp:p>"),
            Ok(false)
        );
    }

    /// 둘째 구역부터는 첫 문단의 새 번호가 첫 쪽 번호를 확정할 때만 켠다(이어 세기 규칙 미확인).
    #[test]
    fn later_sections_need_a_restart_in_their_first_paragraph() {
        let (_, plain) = numbered_section(FIRST);
        assert!(plain.resolve(0).unwrap().is_some());
        assert_eq!(
            plain.resolve(1),
            Err(PageNumberOff::ContinuesPreviousSection)
        );
        let restarted = FIRST.replace(
            "</hp:ctrl></hp:run>",
            r#"</hp:ctrl><hp:ctrl><hp:newNum num="1" numType="PAGE"/></hp:ctrl></hp:run>"#,
        );
        let (_, numbering) = numbered_section(&restarted);
        assert!(numbering.resolve(1).unwrap().is_some());
        let late = format!(
            r#"{FIRST}<hp:p><hp:run><hp:ctrl><hp:newNum num="1" numType="PAGE"/></hp:ctrl></hp:run></hp:p>"#
        );
        assert_eq!(
            numbered_section(&late).1.resolve(1),
            Err(PageNumberOff::ContinuesPreviousSection)
        );
    }

    /// 회귀 잠금(2단계): `<hp:header>`/`<hp:footer>` 안의 문단은 **본문 블록이 아니다**.
    /// 예전엔 `<hp:tc>` 만 blocks 프레임을 밀었기 때문에 머리말의 `</hp:p>` 가 섹션 루트로
    /// push 되어, 머리말 텍스트가 본문 첫 줄에 일반 문단으로 조판됐다(실측 확인됨).
    #[test]
    fn header_and_footer_bodies_never_leak_into_section_blocks() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0"><hp:ctrl><hp:header id="5" applyPageType="ODD"><hp:subList><hp:p><hp:run><hp:t>ZZHEADERZZ</hp:t></hp:run></hp:p></hp:subList></hp:header></hp:ctrl><hp:ctrl><hp:footer id="6" applyPageType="BOTH"><hp:subList><hp:p><hp:run><hp:t>ZZFOOTERZZ</hp:t></hp:run></hp:p></hp:subList></hp:footer></hp:ctrl></hp:run></hp:p><hp:p id="2"><hp:run><hp:t>본문 한 줄</hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        let mut decos = Vec::new();
        parse_section(xml, &mut blocks, &mut decos, &Default::default()).unwrap();

        let text = body_text(&blocks);
        assert!(text.contains("본문 한 줄"), "본문은 그대로: {text}");
        assert!(
            !text.contains("ZZHEADERZZ") && !text.contains("ZZFOOTERZZ"),
            "머리말/꼬리말이 본문으로 샜다: {text}"
        );
        // 호스트 문단 1개 + 본문 문단 1개 = 2개. (예전엔 머리말/꼬리말 문단까지 4개였다.)
        assert_eq!(blocks.len(), 2, "본문 블록 수");

        // 머리말/꼬리말은 IR 의 제자리(Section.decorations)로.
        assert_eq!(decos.len(), 2);
        assert_eq!(decos[0].kind, DecoKind::Header);
        assert_eq!(decos[0].apply, ApplyPage::Odd);
        assert!(body_text(&decos[0].blocks).contains("ZZHEADERZZ"));
        assert_eq!(decos[1].kind, DecoKind::Footer);
        assert_eq!(decos[1].apply, ApplyPage::Both);
        assert!(body_text(&decos[1].blocks).contains("ZZFOOTERZZ"));
    }

    /// #42 / T0: 머리말 안의 표는 본문이 아니라 decorations 로 살아야 한다.
    /// 제보 원문(.hwp/PDF)은 쓰지 않는다 — 최소 구조 XML 만.
    #[test]
    fn header_table_stays_in_decorations_not_body() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0"><hp:ctrl><hp:header id="5" applyPageType="BOTH"><hp:subList><hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:subList><hp:p><hp:run><hp:t>제목표</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hp:subList></hp:header></hp:ctrl></hp:run></hp:p><hp:p id="2"><hp:run><hp:t>본문</hp:t></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        let mut decos = Vec::new();
        parse_section(xml, &mut blocks, &mut decos, &Default::default()).unwrap();

        let body = body_text(&blocks);
        assert!(body.contains("본문"), "본문: {body}");
        assert!(
            !body.contains("제목표"),
            "머리말 표가 본문으로 샜다: {body}"
        );
        assert_eq!(decos.len(), 1);
        assert_eq!(decos[0].kind, DecoKind::Header);
        let deco_tables = decos[0]
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::Table(_)))
            .count();
        assert_eq!(deco_tables, 1, "머리말에 표 1개가 있어야 한다");
        assert!(
            body_text(&decos[0].blocks).contains("제목표"),
            "머리말 표 셀 텍스트: {}",
            body_text(&decos[0].blocks)
        );
    }

    /// 회귀 잠금(2단계): 각주/미주 본문도 본문 블록이 아니라 호스트 런의 `Inline::Note` 로 간다
    /// (.hwp lift 와 같은 구조). 각주가 새면 본문 페이지에 각주 텍스트가 한 줄씩 더 조판된다.
    #[test]
    fn footnote_and_endnote_bodies_become_inline_notes_not_body_blocks() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0"><hp:t>앞</hp:t><hp:ctrl><hp:footNote number="3" suffixChar="41" instId="16"><hp:subList><hp:p><hp:run><hp:t>ZZFOOTNOTEZZ</hp:t></hp:run></hp:p></hp:subList></hp:footNote></hp:ctrl><hp:t>뒤</hp:t></hp:run><hp:run><hp:ctrl><hp:endNote number="1" instId="99"><hp:subList><hp:p><hp:run><hp:t>ZZENDNOTEZZ</hp:t></hp:run></hp:p></hp:subList></hp:endNote></hp:ctrl></hp:run></hp:p></hs:sec>"#;
        let mut blocks = Vec::new();
        let mut decos = Vec::new();
        parse_section(xml, &mut blocks, &mut decos, &Default::default()).unwrap();

        assert!(decos.is_empty());
        assert_eq!(blocks.len(), 1, "호스트 문단 하나뿐");
        let text = body_text(&blocks);
        assert_eq!(text.trim_end(), "앞뒤", "각주 본문이 본문으로 샜다: {text}");

        let Block::Paragraph(p) = &blocks[0] else {
            panic!("문단")
        };
        let notes: Vec<&NoteRef> = p
            .runs
            .iter()
            .flat_map(|r| r.content.iter())
            .filter_map(|i| match i {
                Inline::Note(n) => Some(n),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 2, "각주 + 미주");
        assert_eq!(notes[0].kind, NoteKind::Foot);
        assert_eq!((notes[0].number, notes[0].inst_id), (3, 16));
        assert_eq!(notes[0].suffix_char, 41, "suffixChar 는 WChar 코드");
        assert!(body_text(&notes[0].body).contains("ZZFOOTNOTEZZ"));
        assert_eq!(notes[1].kind, NoteKind::End);
        assert!(body_text(&notes[1].body).contains("ZZENDNOTEZZ"));
    }

    /// #707 — a hidden comment is neither a body block nor a block of the cell it sits in, a table inside it included.
    #[test]
    fn a_hidden_comment_is_no_block_of_the_body_or_a_cell() {
        let comment = |inner: &str| {
            format!("<hp:ctrl><hp:hiddenComment><hp:subList>{inner}</hp:subList></hp:hiddenComment></hp:ctrl>")
        };
        let para = |inner: &str| format!("<hp:p><hp:run>{inner}</hp:run></hp:p>");
        let table = |inner: &str| {
            format!(
                r#"<hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:subList>{inner}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/></hp:tc></hp:tr></hp:tbl>"#
            )
        };
        let hidden = comment(&format!(
            "{}{}",
            para("<hp:t>ZZHIDDENZZ</hp:t>"),
            para(&table(&para("<hp:t>ZZHIDDENZZ</hp:t>")))
        ));
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{}{}</hs:sec>"#,
            para(&format!("{hidden}<hp:t>body</hp:t>")),
            para(&table(&para(&format!("{hidden}<hp:t>cell</hp:t>")))),
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let [Block::Paragraph(first), Block::Table(t), Block::Paragraph(_)] = &blocks[..] else {
            panic!("{blocks:#?}")
        };
        assert_eq!(
            body_text(&[Block::Paragraph(first.clone())]).trim_end(),
            "body"
        );
        assert_eq!(t.cells[0].blocks.len(), 1, "{:#?}", t.cells[0].blocks);
        assert_eq!(body_text(&t.cells[0].blocks).trim_end(), "cell");
    }

    /// 실물 회귀: 머리말이 있는 코퍼스 문서(창도패)를 열었을 때 머리말 문단이 본문 블록에
    /// 없어야 한다 — 합성 XML 이 아니라 한컴이 실제로 쓴 중첩 구조로 잠근다.
    #[test]
    fn real_corpus_header_is_not_a_body_block() {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/private/bench-local-2026/files/독스헌터_창도패__창업도약패키지(일반형)_2025.hwpx"
        );
        let Ok(bytes) = std::fs::read(p) else {
            return; // private 코퍼스가 없는 체크아웃에서는 건너뛴다
        };
        let doc = parse_semantic(&bytes).expect("parse");
        let decos: usize = doc.sections.iter().map(|s| s.decorations.len()).sum();
        assert!(decos > 0, "머리말이 decorations 로 잡혀야 한다");
        for sec in &doc.sections {
            for d in &sec.decorations {
                let deco_text = body_text(&d.blocks);
                let t = deco_text.trim();
                if t.is_empty() {
                    continue;
                }
                assert!(
                    !body_text(&sec.blocks).contains(t),
                    "머리말 텍스트가 본문에도 있다: {t:?}"
                );
            }
        }
    }

    /// Build a minimal in-memory HWPX (ZIP) from `(name, bytes)` parts — a test fixture for the
    /// package-level parse paths. `pub(crate)` so the serializer's round-trip tests can seed the
    /// SAME kind of package (parse → edit → serialize) instead of forking a second builder.
    pub(crate) fn build_test_hwpx(parts: &[(&str, &[u8])]) -> Vec<u8> {
        use zip::write::{SimpleFileOptions, ZipWriter};
        let mut zw = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        for (name, data) in parts {
            zw.start_file(*name, opts).unwrap();
            std::io::Write::write_all(&mut zw, data).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    /// #542 — 본문 문단의 첫 `Inline::Shape` 를 꺼낸다(런 순서대로).
    fn shapes_of(p: &Paragraph) -> Vec<&ShapeRef> {
        p.runs
            .iter()
            .flat_map(|r| &r.content)
            .filter_map(|i| match i {
                Inline::Shape(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    fn para_text(blocks: &[Block]) -> String {
        body_text(blocks)
    }

    /// #542: 한글이 부호 없는 32비트로 쓴 음수 오프셋(`4294967146` = −150)을 음수로 읽는다 — 0 이 아니다.
    #[test]
    fn a_shape_offset_written_as_unsigned_reads_negative() {
        let xml = sec(concat!(
            r#"<hp:p id="1"><hp:run charPrIDRef="3"><hp:rect id="9" textWrap="IN_FRONT_OF_TEXT">"#,
            r#"<hp:sz width="9000" widthRelTo="ABSOLUTE" height="3000" heightRelTo="ABSOLUTE"/>"#,
            r#"<hp:pos treatAsChar="0" vertRelTo="PAPER" horzRelTo="PAPER" vertAlign="TOP" horzAlign="LEFT" vertOffset="4294967146" horzOffset="25"/>"#,
            r#"</hp:rect><hp:t/></hp:run></hp:p>"#,
        ));
        let blocks = parse_sec(&xml);
        let Block::Paragraph(p) = &blocks[0] else {
            panic!("paragraph")
        };
        let s = shapes_of(p)[0];
        assert_eq!((s.vert_offset, s.horz_offset), (-150, 25));
    }

    /// #542: 글자처럼 취급 글상자 — 상자 · 자리 · 테두리 · 채우기 · 안쪽 여백과 글상자 문단을 도형이 가진다.
    /// 글상자 문단은 여전히 본문 흐름에 없고(이슈 80), 호스트는 non-simple · 그 런은 구조 런 그대로다.
    #[test]
    fn a_text_box_rect_is_carried_with_its_box_and_body() {
        let xml = sec(concat!(
            r#"<hp:p id="1"><hp:run charPrIDRef="3"><hp:rect id="9" textWrap="TOP_AND_BOTTOM">"#,
            r#"<hp:offset x="0" y="0"/><hp:orgSz width="9000" height="3000"/><hp:curSz width="9000" height="3000"/>"#,
            r##"<hp:lineShape color="#FF0000" width="33" style="SOLID"/>"##,
            r##"<hc:fillBrush><hc:winBrush faceColor="#00FF00" hatchColor="#000000" alpha="0"/></hc:fillBrush>"##,
            r#"<hp:drawText lastWidth="8000"><hp:textMargin left="283" right="284" top="141" bottom="142"/>"#,
            r#"<hp:subList vertAlign="CENTER"><hp:p><hp:run><hp:t>상자 글</hp:t></hp:run></hp:p></hp:subList></hp:drawText>"#,
            r#"<hp:sz width="9000" widthRelTo="ABSOLUTE" height="3000" heightRelTo="ABSOLUTE"/>"#,
            r#"<hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="10" horzOffset="20"/>"#,
            r#"<hp:outMargin left="1" right="2" top="3" bottom="4"/>"#,
            r#"</hp:rect><hp:t/></hp:run></hp:p>"#,
        ));
        let blocks = parse_sec(&xml);
        assert_eq!(blocks.len(), 1, "글상자 문단은 본문 블록이 아니다");
        assert!(
            !para_text(&blocks).contains("상자 글"),
            "본문 글로 새지 않는다"
        );
        let Block::Paragraph(p) = &blocks[0] else {
            panic!("paragraph")
        };
        assert!(
            !p.source.as_ref().unwrap().simple,
            "호스트는 non-simple 그대로"
        );
        let shapes = shapes_of(p);
        assert_eq!(shapes.len(), 1);
        let s = shapes[0];
        assert_eq!(s.kind, ShapeKind::Rect);
        assert_eq!((s.width, s.height), (9000, 3000));
        assert!(s.treat_as_char);
        assert_eq!(
            (s.vert_rel_to.as_str(), s.horz_rel_to.as_str()),
            ("PARA", "PARA")
        );
        assert_eq!((s.vert_offset, s.horz_offset), (10, 20));
        assert_eq!(s.text_wrap, "TOP_AND_BOTTOM");
        assert_eq!(s.out_margin, [1, 2, 3, 4]);
        assert_eq!(s.line_color, Color::from_hex("#FF0000"));
        assert_eq!((s.line_width, s.line_style), (33, LineStyle::Solid));
        assert_eq!(s.fill, Color::from_hex("#00FF00"));
        let tb = s.text_box.as_ref().expect("글상자");
        assert_eq!(tb.margin, [283, 284, 141, 142]);
        assert_eq!(tb.vert_align, "CENTER");
        assert!(
            para_text(&tb.body).contains("상자 글"),
            "글상자 문단은 도형이 가진다"
        );
    }

    /// #542: 묶음 개체 — 멤버 도형은 묶음의 `children` 이고, 멤버의 글상자 문단은 그 멤버가 가진다.
    /// 묶음 자신의 크기 · 자리는 멤버 뒤에 오는 자기 `<hp:sz>` · `<hp:pos>` 에서 읽는다.
    #[test]
    fn a_group_keeps_its_members_and_their_text_boxes() {
        let xml = sec(concat!(
            r#"<hp:p id="1"><hp:run><hp:container textWrap="TOP_AND_BOTTOM">"#,
            r#"<hp:rect><hp:offset x="100" y="200"/><hp:orgSz width="2000" height="2000"/><hp:curSz width="4000" height="1000"/>"#,
            r#"<hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="100" e4="0" e5="1" e6="200"/><hc:scaMatrix e1="2" e2="0" e3="-60" e4="0" e5="0.5" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo>"#,
            r#"<hp:drawText><hp:subList><hp:p><hp:run><hp:t>멤버 글</hp:t></hp:run></hp:p></hp:subList></hp:drawText></hp:rect>"#,
            r#"<hp:ellipse><hp:curSz width="500" height="500"/></hp:ellipse>"#,
            r#"<hp:sz width="4218" height="4218"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA"/>"#,
            r#"</hp:container><hp:t/></hp:run></hp:p>"#,
        ));
        let blocks = parse_sec(&xml);
        assert_eq!(blocks.len(), 1);
        let Block::Paragraph(p) = &blocks[0] else {
            panic!("paragraph")
        };
        let shapes = shapes_of(p);
        assert_eq!(shapes.len(), 1, "멤버는 따로 인라인이 되지 않는다");
        let g = shapes[0];
        assert_eq!(g.kind, ShapeKind::Container);
        assert_eq!((g.width, g.height, g.treat_as_char), (4218, 4218, true));
        assert_eq!(g.children.len(), 2);
        let m = &g.children[0];
        assert_eq!((m.width, m.height), (4000, 1000));
        assert_eq!(m.group_box, Some([40, 200, 4000, 1000]));
        let body = &m.text_box.as_ref().expect("멤버 글상자").body;
        assert!(para_text(body).contains("멤버 글"));
        assert_eq!(g.children[1].kind, ShapeKind::Other("ellipse".into()));
    }

    /// #542: 글상자 안 그림 · 표의 `<hp:sz>` · `<hp:pos>` 는 도형의 것이 아니다(깊이로 가른다).
    #[test]
    fn objects_inside_a_text_box_do_not_overwrite_the_shape_box() {
        let xml = sec(concat!(
            r#"<hp:p id="1"><hp:run><hp:rect><hp:drawText><hp:subList><hp:p><hp:run>"#,
            r#"<hp:pic><hp:sz width="111" height="222"/><hp:pos treatAsChar="0" vertRelTo="PAPER"/><hc:img binaryItemIDRef="image1"/></hp:pic>"#,
            r#"</hp:run></hp:p></hp:subList></hp:drawText>"#,
            r#"<hp:sz width="7000" height="2000"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA"/>"#,
            r#"</hp:rect><hp:t/></hp:run></hp:p>"#,
        ));
        let blocks = parse_sec(&xml);
        let Block::Paragraph(p) = &blocks[0] else {
            panic!("paragraph")
        };
        let s = shapes_of(p)[0];
        assert_eq!((s.width, s.height, s.treat_as_char), (7000, 2000, true));
        assert_eq!(s.vert_rel_to, "PARA");
        let body = &s.text_box.as_ref().unwrap().body;
        let Block::Paragraph(inner) = &body[0] else {
            panic!("body paragraph")
        };
        assert!(
            inner
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .any(|i| matches!(i, Inline::Image(im) if im.width == 111)),
            "글상자 안 그림은 글상자 문단에 남는다"
        );
    }

    /// #542: 표 칸 안의 도형은 싣지 않는다 — 그 글상자 문단은 지금처럼 칸 문단이다(이슈 80).
    #[test]
    fn a_shape_inside_a_table_cell_is_not_carried() {
        let xml = sec(concat!(
            r#"<hp:p id="1"><hp:run><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc>"#,
            r#"<hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/>"#,
            r#"<hp:subList><hp:p><hp:run><hp:rect><hp:drawText><hp:subList>"#,
            r#"<hp:p><hp:run><hp:t>칸 상자 글</hp:t></hp:run></hp:p></hp:subList></hp:drawText>"#,
            r#"<hp:sz width="5000" height="1000"/></hp:rect></hp:run></hp:p></hp:subList>"#,
            r#"</hp:tc></hp:tr></hp:tbl></hp:run></hp:p>"#,
        ));
        let blocks = parse_sec(&xml);
        let table = blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        let cell_paras: Vec<&Paragraph> = table.cells[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .collect();
        assert!(
            cell_paras.iter().all(|p| shapes_of(p).is_empty()),
            "칸 안 도형은 싣지 않는다"
        );
        assert!(
            para_text(&table.cells[0].blocks).contains("칸 상자 글"),
            "칸 문단은 지금 그대로"
        );
    }

    /// #544 — 글 앞 · 글 뒤로 띄운 표는 표 **자신의** `<hp:pos>`(첫 행 앞) 배치를 `float_placement` 로 읽는다.
    /// 칸 안 도형의 `<hp:pos>` 는 표의 것이 아니다. 음수 오프셋은 부호 없는 32비트로 쓰여 있다(−150).
    fn floating_table_xml(wrap: &str, tac: u8) -> String {
        format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:tbl id="7" zOrder="3" textWrap="{wrap}" rowCnt="1" colCnt="1"><hp:sz width="20000" height="3000"/><hp:pos treatAsChar="{tac}" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="4294967146" horzOffset="14360"/><hp:outMargin left="283" right="283" top="283" bottom="283"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:rect id="9" textWrap="IN_FRONT_OF_TEXT"><hp:sz width="10" height="10"/><hp:pos treatAsChar="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="77" horzOffset="88"/></hp:rect><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="20000" height="3000"/></hp:tc></hp:tr></hp:tbl><hp:t></hp:t></hp:run></hp:p></hs:sec>"#
        )
    }

    fn first_table(blocks: &[Block]) -> &Table {
        blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("표")
    }

    #[test]
    fn a_floating_tables_own_pos_fills_its_float_placement() {
        for wrap in ["IN_FRONT_OF_TEXT", "BEHIND_TEXT"] {
            let mut blocks = Vec::new();
            let xml = floating_table_xml(wrap, 0);
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            let t = first_table(&blocks);
            assert_eq!(
                t.float_placement,
                Some(TableFloat {
                    text_wrap: wrap.into(),
                    vert_rel_to: "PARA".into(),
                    horz_rel_to: "COLUMN".into(),
                    vert_align: "TOP".into(),
                    horz_align: "LEFT".into(),
                    vert_offset: -150,
                    horz_offset: 14_360,
                    z_order: 3,
                }),
                "{wrap}"
            );
            assert_eq!(t.treat_as_char, Some(false), "{wrap}: 리프트와 같다");
            // 호스트는 지금처럼 표 앵커로 표시된다 — 줄을 쓸지는 조판이 정한다(hwp_typeset::SectionFloatTables).
            assert!(blocks
                .iter()
                .any(|b| matches!(b, Block::Paragraph(p) if p.is_table_anchor)));
        }
    }

    /// #544 — 흐름 안 표(위아래 · 어울림 · 글자처럼 취급)는 지금처럼 배치를 싣지 않는다.
    #[test]
    fn a_table_in_the_flow_keeps_no_float_placement() {
        for (wrap, tac) in [
            ("TOP_AND_BOTTOM", 0),
            ("SQUARE", 0),
            ("IN_FRONT_OF_TEXT", 1),
        ] {
            let mut blocks = Vec::new();
            let xml = floating_table_xml(wrap, tac);
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            let t = first_table(&blocks);
            assert_eq!(t.float_placement, None, "{wrap} tac={tac}");
            assert_eq!(t.treat_as_char, None, "{wrap} tac={tac}");
            if wrap == "TOP_AND_BOTTOM" && tac == 0 {
                assert_eq!(t.para_anchor_vert_offset, Some(-150));
            } else {
                assert_eq!(t.para_anchor_vert_offset, None, "{wrap} tac={tac}");
            }
        }
    }

    #[test]
    fn mixed_host_paragraph_captures_para_anchor_offset_and_inline_spacing() {
        let anchored = r#"<hp:tbl id="1" zOrder="0" textWrap="TOP_AND_BOTTOM" rowCnt="1" colCnt="1"><hp:sz width="48000" height="5000"/><hp:pos treatAsChar="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="7306" horzOffset="0"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>A</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="48000" height="5000"/></hp:tc></hp:tr></hp:tbl>"#;
        let inline = r#"<hp:tbl id="2" zOrder="1" textWrap="TOP_AND_BOTTOM" rowCnt="1" colCnt="1"><hp:sz width="48000" height="3000"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>B</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="48000" height="3000"/></hp:tc></hp:tr></hp:tbl>"#;
        for (order, first_is_anchored) in [
            (format!("{anchored}{inline}"), true),
            (format!("{inline}{anchored}"), false),
        ] {
            let xml = format!(
                r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{order}<hp:t/></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="3000" spacing="900" horzpos="0" horzsize="48000"/></hp:linesegarray></hp:p></hs:sec>"#
            );
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            let tables: Vec<&Table> = blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(tables.len(), 2);
            let (a, i) = if first_is_anchored {
                (tables[0], tables[1])
            } else {
                (tables[1], tables[0])
            };
            assert_eq!(a.para_anchor_vert_offset, Some(7306));
            assert!(!a.in_host_line);
            assert_eq!(a.source_anchor_spacing_after, 0);
            assert_eq!(i.para_anchor_vert_offset, None);
            assert!(i.in_host_line);
            if first_is_anchored {
                assert!(i.host_line_stored);
                assert_eq!(i.source_anchor_spacing_after, 900);
            }
        }
    }

    /// #543 PR-2 — 캡션 있는 표 하나를 `edit` 로 고쳐 저장한 `(패키지, section0.xml)` 와 고치기 전 캡션.
    fn save_captioned_table(
        attrs: &str,
        edit: impl Fn(&mut Table),
    ) -> (Vec<u8>, String, TableCaption) {
        save_captioned_section(&captioned_table_xml(attrs, ""), edit)
    }

    /// [`save_captioned_table`] for a given section XML whose first block is the captioned table.
    fn save_captioned_section(
        section: &str,
        edit: impl Fn(&mut Table),
    ) -> (Vec<u8>, String, TableCaption) {
        let bytes = build_test_hwpx(&[
            ("mimetype", b"application/hwp+zip"),
            ("Contents/header.xml", b"<hh:head></hh:head>"),
            ("Contents/section0.xml", section.as_bytes()),
        ]);
        let mut doc = parse_semantic(&bytes).expect("parse test hwpx");
        let before = first_table(&doc.sections[0].blocks)
            .caption
            .clone()
            .expect("캡션");
        let sec = &mut doc.sections[0];
        sec.dirty.mark();
        let t = sec
            .blocks
            .iter_mut()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("표");
        t.dirty.mark();
        edit(t);
        let out = crate::serialize::serialize(&doc).expect("serialize");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(out.clone())).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut z.by_name("Contents/section0.xml").unwrap(), &mut xml)
            .unwrap();
        (out, xml, before)
    }

    /// 캡션 비교 열쇠 — 위치 · 간격 · 너비 · 최대 너비 · fullSz · 글.
    fn caption_key(c: &TableCaption) -> (TableCaptionPosition, i32, i32, i32, bool, String) {
        (
            c.position,
            c.spacing,
            c.width,
            c.max_width,
            c.include_margin,
            block_text(&c.blocks),
        )
    }

    const TOP_CAPTION: &str = r#"side="TOP" fullSz="0" width="8504" gap="850" lastWidth="48047""#;

    /// #543 PR-2 — 칸 글만 고친 표(칸 조각 고치기 경로)와 행 · 열 구조를 고친 표(구조 다시 쓰기 경로)는 캡션을
    /// 원본 바이트 그대로 둔다 — 하나만 · 빠짐없이. 가장 흔한 고침(칸 채우기)이 캡션을 잃거나 둘로 만들면 안 된다.
    #[test]
    fn cell_and_structural_edits_keep_the_caption_bytes() {
        let original = captioned_table_xml(TOP_CAPTION, "");
        let open = original.find("<hp:caption ").unwrap();
        let close = original.find("</hp:caption>").unwrap() + "</hp:caption>".len();
        let caption_bytes = &original[open..close];
        let set_cell_text = |t: &mut Table| {
            let cell = &mut t.cells[0];
            let Some(Block::Paragraph(p)) = cell.blocks.first_mut() else {
                panic!("칸 문단")
            };
            p.runs[0].content = vec![Inline::Text("칸 고침".into())];
            p.dirty.mark();
            cell.dirty.mark();
        };
        for structural in [false, true] {
            let name = if structural { "구조" } else { "칸 글" };
            let (out, xml, before) = save_captioned_table(TOP_CAPTION, |t| {
                set_cell_text(t);
                t.structure_edited = structural;
            });
            assert!(xml.contains("칸 고침"), "{name}: 칸 글을 고쳤다: {xml}");
            assert_eq!(xml.matches("<hp:caption ").count(), 1, "{name}: {xml}");
            assert!(
                xml.contains(caption_bytes),
                "{name}: 캡션 바이트 그대로: {xml}"
            );
            let reread = parse_semantic(&out).expect("다시 읽기");
            let after = first_table(&reread.sections[0].blocks)
                .caption
                .clone()
                .expect("다시 읽은 캡션");
            assert_eq!(caption_key(&after), caption_key(&before), "{name}");
        }
    }

    /// #543 PR-2 리뷰 — 캡션 안에 표가 있는 표의 행 · 열 구조를 고쳐 저장해도 XML 이 깨지지 않는다. 구조 다시 쓰기가
    /// 원본에서 행 앞까지를 베낄 때 캡션 안 표의 `<hp:tr` 을 표 자신의 첫 행으로 잡아 캡션을 반쯤 자르고, 다시 열면 그
    /// 구역의 블록이 0개였다(main 에도 있던 결함). 열 너비 편집(통째로 다시 쓰기)도 같은 문서로 본다.
    #[test]
    fn a_table_in_a_caption_survives_structural_and_whole_rewrites() {
        let inner = r#"<hp:tbl id="8" rowCnt="1" colCnt="1"><hp:sz width="5000" height="1000"/><hp:pos treatAsChar="1"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="141" right="141" top="141" bottom="141"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>안쪽</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="5000" height="1000"/></hp:tc></hp:tr></hp:tbl>"#;
        let section = captioned_table_xml(TOP_CAPTION, "").replacen(
            "<hp:t>캡션 글</hp:t></hp:run>",
            &format!("<hp:t>캡션 글</hp:t>{inner}</hp:run>"),
            1,
        );
        let open = section.find("<hp:caption ").unwrap();
        let close = section.find("</hp:caption>").unwrap() + "</hp:caption>".len();
        let caption_bytes = &section[open..close];
        let set_cell_text = |t: &mut Table| {
            let cell = &mut t.cells[0];
            let Some(Block::Paragraph(p)) = cell.blocks.first_mut() else {
                panic!("칸 문단")
            };
            p.runs[0].content = vec![Inline::Text("칸 고침".into())];
            p.dirty.mark();
            cell.dirty.mark();
        };
        for (name, structural) in [("구조", true), ("통째로", false)] {
            let (out, xml, before) = save_captioned_section(&section, |t| {
                set_cell_text(t);
                if structural {
                    t.structure_edited = true;
                } else {
                    t.col_widths = vec![18_000];
                    t.geometry_edited = true;
                }
            });
            assert_eq!(xml.matches("<hp:caption ").count(), 1, "{name}: {xml}");
            if structural {
                assert!(
                    xml.contains(caption_bytes),
                    "{name}: 캡션 바이트 그대로: {xml}"
                );
            }
            let reread = parse_semantic(&out).expect("다시 읽기");
            let blocks = &reread.sections[0].blocks;
            assert!(body_text(blocks).contains("본문"), "{name}: 본문이 남는다");
            let t = first_table(blocks);
            assert_eq!(block_text(&t.cells[0].blocks), "칸 고침", "{name}: 칸 글");
            let after = t.caption.clone().expect("다시 읽은 캡션");
            // 통째로 다시 쓰기는 표를 품은 문단에 빈 앵커 문단을 하나 더 만든다 — 칸 글과 같은 기존 쓰기
            // 동작(글은 잃지 않는다). 그래서 빈 문단을 빼고 견준다.
            let key = |c: &TableCaption| {
                let mut k = caption_key(c);
                k.5 =
                    k.5.split('|')
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("|");
                k
            };
            assert_eq!(key(&after), key(&before), "{name}");
            let nested = after
                .blocks
                .iter()
                .find_map(|b| match b {
                    Block::Table(nt) => Some(nt),
                    Block::Paragraph(_) => None,
                })
                .expect("캡션 안 표");
            assert_eq!(
                block_text(&nested.cells[0].blocks),
                "안쪽",
                "{name}: 캡션 안 표"
            );
        }
    }

    /// #543 PR-2 — 캡션이 있는 표를 통째로 다시 쓰면(열 너비 편집) `<hp:caption>` 이 OWPML 자리(바깥 여백 다음 ·
    /// 안 여백 앞)에 같은 속성 · 글로 써지고, 다시 읽으면 같은 캡션이다. 예전에는 캡션이 빠졌다.
    #[test]
    fn a_rewritten_tables_caption_is_written_back() {
        for (attrs, written) in [
            (
                TOP_CAPTION,
                r#"<hp:caption side="TOP" fullSz="0" width="8504" gap="850" lastWidth="48047">"#,
            ),
            (
                r#"side="LEFT" fullSz="1" width="3000" gap="300" lastWidth="9000""#,
                r#"<hp:caption side="LEFT" fullSz="1" width="3000" gap="300" lastWidth="9000">"#,
            ),
            (
                r#"side="RIGHT" fullSz="0" width="2500" gap="200" lastWidth="7000""#,
                r#"<hp:caption side="RIGHT" fullSz="0" width="2500" gap="200" lastWidth="7000">"#,
            ),
            (
                r#"side="BOTTOM" fullSz="1" width="6000" gap="500" lastWidth="30000""#,
                r#"<hp:caption side="BOTTOM" fullSz="1" width="6000" gap="500" lastWidth="30000">"#,
            ),
        ] {
            let (out, xml, before) = save_captioned_table(attrs, |t| {
                t.col_widths = vec![18_000];
                t.geometry_edited = true;
            });
            assert!(
                xml.contains(r#"<hp:cellSz width="18000""#),
                "표를 통째로 다시 썼다: {xml}"
            );
            assert_eq!(xml.matches("<hp:caption ").count(), 1, "{xml}");
            let at = |needle: &str| {
                xml.find(needle)
                    .unwrap_or_else(|| panic!("{needle}: {xml}"))
            };
            let (out_margin, caption, in_margin, tr) = (
                at("<hp:outMargin"),
                at(written),
                at("<hp:inMargin"),
                at("<hp:tr>"),
            );
            assert!(
                out_margin < caption && caption < in_margin && in_margin < tr,
                "{xml}"
            );
            assert!(xml[caption..in_margin].contains("캡션 글"), "{xml}");
            let reread = parse_semantic(&out).expect("다시 읽기");
            let blocks = &reread.sections[0].blocks;
            let after = first_table(blocks).caption.clone().expect("다시 읽은 캡션");
            assert_eq!(caption_key(&after), caption_key(&before));
            assert!(
                !block_text(blocks).contains("캡션 글"),
                "본문 흐름에 섞이지 않는다"
            );
        }
    }

    /// #544 — 파싱한 글 앞 표를 통째로 다시 쓰면(열 너비 · 행 높이 편집) 떠 있는 배치가 그대로 남는다.
    /// 예전에는 `float_placement` 가 비어 있어 `treatAsChar="1"` 인라인 표로 바뀌어 써졌다.
    #[test]
    fn a_rewritten_floating_table_keeps_its_placement() {
        let section = floating_table_xml("IN_FRONT_OF_TEXT", 0);
        let bytes = build_test_hwpx(&[
            ("mimetype", b"application/hwp+zip"),
            ("Contents/header.xml", b"<hh:head></hh:head>"),
            ("Contents/section0.xml", section.as_bytes()),
        ]);
        let mut doc = parse_semantic(&bytes).expect("parse test hwpx");
        let sec = &mut doc.sections[0];
        sec.dirty.mark();
        let t = sec
            .blocks
            .iter_mut()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("표");
        t.col_widths = vec![18_000];
        t.geometry_edited = true;
        t.dirty.mark();
        let out = crate::serialize::serialize(&doc).expect("serialize");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut z.by_name("Contents/section0.xml").unwrap(), &mut xml)
            .unwrap();
        let open = xml.find("<hp:tbl ").expect("표를 다시 썼다");
        let head = &xml[open..xml[open..].find("<hp:outMargin").unwrap() + open];
        assert!(head.contains(r#"textWrap="IN_FRONT_OF_TEXT""#), "{head}");
        assert!(head.contains(r#"treatAsChar="0""#), "{head}");
        // #690 — 크기만 고치므로 배치는 원본 표기 그대로다(부호 없는 32비트로 적은 -150).
        assert!(head.contains(r#"vertOffset="4294967146""#), "{head}");
        assert!(head.contains(r#"horzOffset="14360""#), "{head}");
        assert!(head.contains(r#"zOrder="3""#), "{head}");
    }

    /// #543 — 표 자신의 `<hp:caption>` 을 `Table.caption` 으로 읽는다(.hwp 리프트와 같은 값 대응). 캡션 문단은
    /// 본문 흐름에 섞이지 않는다(이슈 80). 칸 안 표의 캡션은 그 칸 안 표가 가진다.
    fn captioned_table_xml(caption_attrs: &str, inner: &str) -> String {
        format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:tbl id="7" rowCnt="1" colCnt="1"><hp:sz width="20000" height="3000"/><hp:pos treatAsChar="1"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:caption {caption_attrs}><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP"><hp:p id="0" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>캡션 글</hp:t></hp:run></hp:p></hp:subList></hp:caption><hp:inMargin left="510" right="510" top="141" bottom="141"/><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>칸</hp:t>{inner}</hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="20000" height="3000"/></hp:tc></hp:tr></hp:tbl><hp:t></hp:t></hp:run></hp:p><hp:p id="2"><hp:run><hp:t>본문</hp:t></hp:run></hp:p></hs:sec>"#
        )
    }

    /// #543 — 표 캡션 안에 그림 · 수식 · 도형이 있고 그것이 자기 캡션을 가져도, 표 캡션은 표 자신의 글이다. 안쪽
    /// 캡션이 먼저 닫히면서 표의 캡션 자리를 가져가면 안쪽 캡션 글이 표 캡션으로 그려지고 진짜 캡션은 알림 없이
    /// 버려진다(리뷰 실측: 그림 · 수식에서 그랬다). 안쪽 캡션 글은 본문 흐름에도 섞이지 않는다.
    #[test]
    fn an_object_caption_inside_a_table_caption_does_not_take_it() {
        let own = |text: &str| {
            format!(
                r#"<hp:caption side="BOTTOM" fullSz="0" width="1000" gap="100" lastWidth="1000"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP"><hp:p id="0" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p></hp:subList></hp:caption>"#
            )
        };
        let geometry = r#"<hp:sz width="1000" height="1000"/><hp:pos treatAsChar="1"/>"#;
        for (name, object) in [
            (
                "그림",
                format!(r#"<hp:pic id="11">{geometry}{}</hp:pic>"#, own("그림 캡션")),
            ),
            (
                "수식",
                format!(
                    r#"<hp:equation id="12" version="Equation Version 60">{geometry}{}<hp:script>x</hp:script></hp:equation>"#,
                    own("수식 캡션")
                ),
            ),
            (
                "도형",
                format!(
                    r#"<hp:rect id="13">{geometry}{}</hp:rect>"#,
                    own("도형 캡션")
                ),
            ),
        ] {
            let xml = captioned_table_xml(
                r#"side="TOP" fullSz="0" width="8504" gap="850" lastWidth="48047""#,
                "",
            )
            .replacen(
                "<hp:t>캡션 글</hp:t></hp:run>",
                &format!("<hp:t>캡션 글</hp:t>{object}<hp:t>뒤</hp:t></hp:run>"),
                1,
            );
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            let caption = first_table(&blocks).caption.as_ref().expect("표 캡션");
            assert_eq!(
                block_text(&caption.blocks),
                "캡션 글뒤",
                "{name}: 표 캡션은 표 자신의 글"
            );
            assert!(
                !body_text(&blocks).contains("캡션"),
                "{name}: 본문 흐름 격리"
            );
        }
    }

    fn block_text(blocks: &[Block]) -> String {
        blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(
                    p.runs
                        .iter()
                        .flat_map(|r| &r.content)
                        .filter_map(|i| match i {
                            Inline::Text(t) => Some(t.as_str()),
                            _ => None,
                        })
                        .collect::<String>(),
                ),
                Block::Table(_) => None,
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn a_tables_own_caption_is_read_into_table_caption() {
        let xml = captioned_table_xml(
            r#"side="TOP" fullSz="0" width="8504" gap="850" lastWidth="48047""#,
            "",
        );
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let t = first_table(&blocks);
        let caption = t.caption.as_ref().expect("캡션");
        assert_eq!(caption.position, TableCaptionPosition::Top);
        assert_eq!(
            (
                caption.spacing,
                caption.width,
                caption.max_width,
                caption.include_margin
            ),
            (850, 8504, 48047, false)
        );
        assert_eq!(block_text(&caption.blocks), "캡션 글");
        // 본문 흐름에는 없다(이슈 80) — 최상위 문단은 표 호스트 · 「본문」 둘.
        let body = block_text(&blocks);
        assert!(!body.contains("캡션"), "{body}");
        assert!(body.contains("본문"));
        // 칸 글에도 섞이지 않는다.
        assert_eq!(block_text(&t.cells[0].blocks), "칸");
    }

    /// #543 — `side` 넷 · `fullSz` · 값 없는 속성.
    #[test]
    fn caption_sides_and_defaults() {
        for (side, want) in [
            ("LEFT", TableCaptionPosition::Left),
            ("RIGHT", TableCaptionPosition::Right),
            ("BOTTOM", TableCaptionPosition::Bottom),
        ] {
            let xml = captioned_table_xml(&format!(r#"side="{side}" fullSz="1""#), "");
            let mut blocks = Vec::new();
            parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
            let caption = first_table(&blocks).caption.clone().expect("캡션");
            assert_eq!(caption.position, want, "{side}");
            assert!(caption.include_margin, "{side}");
            assert_eq!(
                (caption.spacing, caption.width, caption.max_width),
                (0, 0, 0)
            );
        }
    }

    /// #543 — 칸 안 표의 캡션은 그 칸 안 표의 것이다(바깥 표의 캡션이 아니다).
    #[test]
    fn a_nested_tables_caption_belongs_to_the_nested_table() {
        let inner = r#"<hp:tbl id="8" rowCnt="1" colCnt="1"><hp:sz width="5000" height="1000"/><hp:pos treatAsChar="1"/><hp:caption side="BOTTOM" gap="300"><hp:subList><hp:p><hp:run><hp:t>안쪽 캡션</hp:t></hp:run></hp:p></hp:subList></hp:caption><hp:tr><hp:tc><hp:subList><hp:p><hp:run><hp:t>안</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="5000" height="1000"/></hp:tc></hp:tr></hp:tbl>"#;
        let xml = captioned_table_xml(r#"side="TOP" gap="850""#, inner);
        let mut blocks = Vec::new();
        parse_section(&xml, &mut blocks, &mut Vec::new(), &Default::default()).unwrap();
        let outer = first_table(&blocks);
        assert_eq!(
            block_text(&outer.caption.as_ref().unwrap().blocks),
            "캡션 글"
        );
        let nested = outer.cells[0]
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("칸 안 표");
        let caption = nested.caption.as_ref().expect("안쪽 캡션");
        assert_eq!(caption.position, TableCaptionPosition::Bottom);
        assert_eq!(block_text(&caption.blocks), "안쪽 캡션");
        assert!(!block_text(&outer.cells[0].blocks).contains("캡션"));
    }
}
