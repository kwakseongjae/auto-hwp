//! HWPX serializer — round-trip-safe via **verbatim passthrough**.
//!
//! Strategy (PLAN §4): rebuild the ZIP from the original package, copying every untouched
//! part **byte-verbatim** (`zip::ZipWriter::raw_copy_file`, which preserves compression,
//! per-entry metadata, and order — so mimetype-first/STORED + the PR#40 namespace/standalone
//! surface are preserved for free). Only **dirty** sections are re-emitted, and even then we
//! patch the original section XML surgically (append new paragraphs) rather than regenerate it
//! from the lossy AST — so existing formatted content is never lost.

use crate::package::Package;
use crate::parse::SOURCE_PART_TAG;
use crate::synth;
use crate::text_xml::{self, TextWriter};
use hwp_model::prelude::*;
use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use zip::write::{SimpleFileOptions, ZipWriter};
use zip::{CompressionMethod, ZipArchive};

/// The result of pass 1: the fully-patched header.xml (fonts + charPr + paraPr pools) plus the
/// index→IDRef maps the section patcher uses to reference the synthesized shapes.
#[derive(Default)]
struct SynthPlan {
    /// char_shape index → synthesized `charPrIDRef` (only NON-default shapes; default → plain ref).
    char_ref: BTreeMap<usize, String>,
    /// para_shape index → synthesized `paraPrIDRef` (only NON-default shapes; default → base ref).
    para_ref: BTreeMap<usize, String>,
    /// #483 — derived para_shape indices whose patch changes line layout (align · line spacing): an
    /// open-tag-only re-emit that moves to a NEW id drops the paragraph's stale `<hp:linesegarray>`.
    relayout_para: std::collections::BTreeSet<usize>,
    /// #356: POOL-resolved char_shape index (from the original header pool, [`SemanticDoc::
    /// hwpx_pool_char_shapes`]) → an ORIGINAL `charPrIDRef` with that exact value. Pool shapes are
    /// never synthesized (an unedited run keeps its own original ref), so a run WITHOUT an original
    /// open tag — a new paragraph's run — needs this to avoid falling back to the section's plain ref.
    pool_char_ref: BTreeMap<usize, String>,
    /// #356: the paragraph twin of [`SynthPlan::pool_char_ref`]. A NEW paragraph (SplitParagraph
    /// tail, InsertParagraphAt that inherits a neighbour's shape) carries a pool para_shape index but
    /// no original `<hp:p>` open tag; without this it fell back to the section's LAST `paraPrIDRef`
    /// (Hancom then drew it with an unrelated alignment / line spacing). NOT consulted when patching
    /// an existing paragraph's original open tag (`patch_para_open_tag`) — that stays byte-verbatim.
    pool_para_ref: BTreeMap<usize, String>,
    /// Canonical borderFill key ([`bf_key`]: 4 edges + optional shade) → synthesized (or reused)
    /// `borderFillIDRef`. Replaces the old shade-only map (issue 054, F2): a cell/table with real
    /// lifted borders gets a faithful borderFill, not just a background clone.
    bf_ref: BTreeMap<String, String>,
    /// style name/engName → existing `<hh:style>` (id + paraPr/charPr). Read-only; no synthesis.
    style_map: BTreeMap<String, synth::StyleRef>,
    /// The fully-synthesized header.xml to emit, or None if nothing needed synthesizing.
    header_out: Option<String>,
    /// A-6: the document had NO table to borrow a borderFill from, but the emitted content contains
    /// one — the id of the synthesized (or reused) default thin-solid table borderFill. Becomes the
    /// table ref for emission and the base clone for per-cell border/shade synthesis.
    default_table_bf: Option<String>,
    /// #691 — U+3000 in text with no original of its own stands for `<hp:fwSpace/>`
    /// ([`text_xml::wide_blank_is_element`]).
    wide_blank_is_element: bool,
}

impl SynthPlan {
    /// IDRef for a char_shape index in EMITTED (new) content: synthesized id, else the original pool
    /// id of an equal pool shape (#356), else `None` (caller falls back to its plain/style ref).
    fn char_id(&self, idx: usize) -> Option<String> {
        self.char_ref
            .get(&idx)
            .or_else(|| self.pool_char_ref.get(&idx))
            .cloned()
    }

    /// IDRef for a para_shape index in EMITTED (new) content — see [`SynthPlan::char_id`].
    fn para_id(&self, idx: usize) -> Option<String> {
        self.para_ref
            .get(&idx)
            .or_else(|| self.pool_para_ref.get(&idx))
            .cloned()
    }
}

/// #356 · #387: map every POOL-resolved shape index to the ORIGINAL header id it was parsed from.
///
/// The parser gives each original id its own index ([`SemanticDoc::hwpx_pool_para_ids`]), so this is
/// an exact inverse — no value comparison. (#356 first compared the parsed `ParaShape`/`CharShape`
/// values, which are lossy: ids that differ only in `<hh:heading>` 글머리표/번호/개요 수준, `condense`,
/// `lineWrap`, `autoSpacing`, 글자 `symMark` · `<hh:shadow>` … were interchangeable, and a rebuilt
/// table cell's ☐ bullet paragraphs came out as their bullet-less twin.)
fn pool_origin_ids(doc: &SemanticDoc) -> (BTreeMap<usize, String>, BTreeMap<usize, String>) {
    let ids = |m: &BTreeMap<usize, u64>| m.iter().map(|(&i, id)| (i, id.to_string())).collect();
    (ids(&doc.hwpx_pool_char_ids), ids(&doc.hwpx_pool_para_ids))
}

/// Serialize a `SemanticDoc` (parsed from HWPX) back to HWPX bytes.
pub fn serialize(doc: &SemanticDoc) -> Result<Vec<u8>> {
    // FROM-SCRATCH path (HWP5→HWPX converter): a doc with no original HWPX provenance — e.g. one
    // lifted from a binary .hwp — has nothing to patch in place. Synthesize a complete HWPX by
    // seeding the embedded Skeleton and re-entering this function. HWPX-in docs ALWAYS carry
    // SOURCE_PART_TAG (set at parse), so they never take this branch — the round-trip path below
    // runs byte-identically to before. This invariant is what makes the change non-regressing.
    if doc
        .passthrough
        .parts
        .iter()
        .all(|p| p.tag != SOURCE_PART_TAG)
    {
        return serialize_from_scratch(doc);
    }
    let src = doc
        .passthrough
        .parts
        .iter()
        .find(|p| p.tag == SOURCE_PART_TAG)
        .ok_or_else(|| {
            Error::Serialize("no original HWPX provenance (parse an HWPX first)".into())
        })?;

    let pkg = Package::open(&src.bytes)?;
    // #421: seeded from the built-in SKELETON (the from-scratch path) → its document metadata is the
    // template author's, not the user's, and must not ride along.
    let from_skeleton = src.bytes.as_slice() == SKELETON;
    let section_names = pkg.section_part_names();
    let header_name = pkg
        .part_names
        .iter()
        .find(|n| n.to_ascii_lowercase().ends_with("header.xml"))
        .cloned();
    let header_xml = pkg
        .read_header()
        .map(|b| String::from_utf8_lossy(&b).into_owned());

    let source_table_ref = find_table_borderfill(&pkg);

    // PASS 1 — synthesis plan: turn the dirty content's interned non-default Char/ParaShapes,
    // fonts, and cell shades into new header pool entries (ids above the existing max), so the
    // body can reference real, valid pool entries instead of reusing existing (mismatched) ones.
    let mut plan = build_synth_plan(doc, header_xml.as_deref(), source_table_ref.as_deref());
    plan.wide_blank_is_element = text_xml::wide_blank_is_element(
        doc.sections
            .iter()
            .filter_map(|s| s.provenance.raw.as_deref()),
    );
    // A-6: no table in the document → the synthesized default table borderFill (when any table is
    // emitted). Only when the header has no borderFill pool at all does the legacy "highest id"
    // guess remain (that fill is usually 선없음, so the table had no visible lines in Hancom).
    let table_ref = source_table_ref
        .or_else(|| plan.default_table_bf.clone())
        .or_else(|| header_borderfill_fallback(&pkg));

    let mut zin = ZipArchive::new(Cursor::new(src.bytes.clone()))
        .map_err(|e| Error::Serialize(format!("reopen source: {e}")))?;
    let names: Vec<String> = (0..zin.len())
        .map(|i| zin.by_index(i).map(|f| f.name().to_string()))
        .collect::<std::result::Result<_, _>>()
        .map_err(|e: zip::result::ZipError| Error::Serialize(format!("read entries: {e}")))?;

    // v2 PART-GENERATOR: the seed package may have FEWER section parts than the doc has sections —
    // the from-scratch converter seeds only the Skeleton's section0, but a lifted .hwp can be
    // multi-section. Append the missing `Contents/section{k}.xml` parts + any embedded images, and
    // register them in `content.hpf`. HWPX-in seeds already have a part per section and no
    // doc.bin_data → nothing extra is appended → the round-trip stays byte-identical (non-regression).
    let new_section_items: Vec<(String, String)> = (section_names.len()..doc.sections.len())
        .map(|k| (format!("section{k}"), format!("Contents/section{k}.xml")))
        .collect();
    // #357: `<hh:head secCnt>` must equal the section count. The seed (Skeleton) says 1, and the
    // header is otherwise only re-emitted when pools were synthesized — so a multi-section .hwp
    // shipped `secCnt="1"` with N section parts, and Hancom showed only the first section. Rewrite
    // it exactly when we append section parts; an HWPX-in seed already has a part per section, so
    // its header stays byte-identical.
    if !new_section_items.is_empty() {
        if let Some(h) = plan.header_out.take().or_else(|| header_xml.clone()) {
            plan.header_out = Some(set_head_sec_cnt(&h, doc.sections.len()));
        }
    }
    // Only inject images the seed package LACKS. HWPX-in pictures (Batch D #196) are now parsed into
    // `doc.bin_data`, but their BinData parts already exist in the source zip and ride along verbatim
    // — re-injecting them would duplicate the part + its `content.hpf` manifest entry. Filtering here
    // keeps the HWPX-in round-trip byte-identical; a lifted .hwp's images (absent from the Skeleton)
    // still get injected.
    let image_items: Vec<ImageItem> = collect_image_items(doc)
        .into_iter()
        .filter(|img| !names.iter().any(|n| n.eq_ignore_ascii_case(&img.href)))
        .collect();
    let content_hpf_name = names
        .iter()
        .find(|n| n.to_ascii_lowercase().ends_with("content.hpf"))
        .cloned();

    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for (i, name) in names.iter().enumerate() {
        let is_header = header_name.as_deref() == Some(name.as_str());
        let dirty_section = section_names
            .iter()
            .position(|n| n == name)
            .and_then(|si| doc.sections.get(si))
            .filter(|s| s.dirty.is_dirty());

        let is_content_hpf = content_hpf_name.as_deref() == Some(name.as_str())
            && (from_skeleton || !new_section_items.is_empty() || !image_items.is_empty());

        if is_header && plan.header_out.is_some() {
            // PASS 2a — emit the fully-synthesized header.xml (fonts + charPr + paraPr pools).
            let patched = plan.header_out.as_deref().unwrap_or_default();
            out.start_file(name, deflate)
                .map_err(|e| Error::Serialize(e.to_string()))?;
            out.write_all(patched.as_bytes())
                .map_err(|e| Error::Io(e.to_string()))?;
        } else if is_content_hpf {
            // PASS 2c — register the appended section/image parts in the package manifest + spine.
            let orig = pkg.read_part(name).unwrap_or_default();
            let mut patched = patch_content_hpf(
                &String::from_utf8_lossy(&orig),
                &new_section_items,
                &image_items,
            );
            if from_skeleton {
                patched = clear_template_metadata(&patched);
            }
            out.start_file(name, deflate)
                .map_err(|e| Error::Serialize(e.to_string()))?;
            out.write_all(patched.as_bytes())
                .map_err(|e| Error::Io(e.to_string()))?;
        } else if let Some(sec) = dirty_section {
            // PASS 2b — patch the section: append dirty blocks, referencing synthesized shapes.
            let orig = sec.provenance.raw.as_deref().unwrap_or(b"");
            let patched = patch_section_xml(orig, sec, table_ref.as_deref(), &plan);
            out.start_file(name, deflate)
                .map_err(|e| Error::Serialize(e.to_string()))?;
            out.write_all(&patched)
                .map_err(|e| Error::Io(e.to_string()))?;
        } else {
            // Verbatim copy: preserves compression, metadata, order (and STORED mimetype).
            let raw = zin
                .by_index_raw(i)
                .map_err(|e| Error::Serialize(e.to_string()))?;
            out.raw_copy_file(raw)
                .map_err(|e| Error::Serialize(e.to_string()))?;
        }
    }

    // PASS 3 — append parts the seed package lacked: extra sections, then embedded images. (Empty
    // for HWPX-in + v1 single-section → the zip is byte-identical to before.)
    for k in section_names.len()..doc.sections.len() {
        if let Some(sec) = doc.sections.get(k) {
            let orig = sec.provenance.raw.as_deref().unwrap_or(b"");
            let patched = patch_section_xml(orig, sec, table_ref.as_deref(), &plan);
            out.start_file(format!("Contents/section{k}.xml"), deflate)
                .map_err(|e| Error::Serialize(e.to_string()))?;
            out.write_all(&patched)
                .map_err(|e| Error::Io(e.to_string()))?;
        }
    }
    for img in &image_items {
        if let Some(bytes) = doc
            .bin_data
            .iter()
            .find(|b| b.bin_ref == img.bin_ref)
            .map(|b| &b.bytes)
        {
            out.start_file(&img.href, deflate)
                .map_err(|e| Error::Serialize(e.to_string()))?;
            out.write_all(bytes).map_err(|e| Error::Io(e.to_string()))?;
        }
    }

    let cur = out.finish().map_err(|e| Error::Serialize(e.to_string()))?;
    Ok(cur.into_inner())
}

/// Set `secCnt` on the `<hh:head …>` open tag (only there — never a same-named attr elsewhere),
/// inserting it when absent (#357).
fn set_head_sec_cnt(header: &str, count: usize) -> String {
    let Some(start) = header.find("<hh:head") else {
        return header.to_string();
    };
    let Some(end) = header[start..].find('>').map(|i| start + i) else {
        return header.to_string();
    };
    let tag = &header[start..end];
    let new_tag = if tag.contains(" secCnt=\"") {
        synth::set_attr(tag, "secCnt", &count.to_string())
    } else {
        let body = tag.strip_suffix('/').unwrap_or(tag);
        let slash = if body.len() < tag.len() { "/" } else { "" };
        format!("{body} secCnt=\"{count}\"{slash}")
    };
    format!("{}{}{}", &header[..start], new_tag, &header[end..])
}

/// The embedded base HWPX template — a minimal, Hancom-authored single-section package. The
/// from-scratch synthesizer seeds it and re-enters the patch pipeline. Every invariant it relies on
/// (default charPr/paraPr id=0, pool ids, the secPr-carrying section0 stub) is pinned by
/// `synth::tests::skeleton_pin_invariants`, so a regeneration can't silently break synthesis.
const SKELETON: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/hwpx/Skeleton.hwpx"
));

/// Synthesize a COMPLETE HWPX from a `SemanticDoc` with no original HWPX provenance (the HWP5→HWPX
/// converter path). Strategy: clone the doc, seed the embedded [`SKELETON`] as its `SOURCE_PART_TAG`
/// provenance and the section's `provenance.raw` (the base `section0.xml`, which carries the
/// mandatory `secPr`), mark all content dirty, then RE-ENTER [`serialize`] so the existing,
/// oracle-tested synth/patch pipeline runs unchanged against the Skeleton header + section.
///
/// v2: MULTI-SECTION + IMAGES are supported. Every section is seeded from the Skeleton's section0
/// (which carries the mandatory secPr) as its `provenance.raw` base; the part-generator in
/// `serialize()` then appends `Contents/section1..N.xml` + `BinData/*` and registers them in
/// `content.hpf`. The shared header pools are synthesized once across ALL sections.
fn serialize_from_scratch(doc: &SemanticDoc) -> Result<Vec<u8>> {
    // The base section0.xml each section's body patcher appends lifted blocks into (before </hs:sec>);
    // it carries the secPr, so every emitted section gets one.
    let base_section0 = Package::open(SKELETON)?.read_part("Contents/section0.xml")?;

    let mut seeded = doc.clone();
    seeded.passthrough.push(SOURCE_PART_TAG, SKELETON.to_vec());
    for sec in &mut seeded.sections {
        sec.provenance.raw = Some(base_section0.clone());
        sec.dirty.mark();
        bake_stored_line_rows(&mut sec.blocks);
        drop_stale_line_records(&mut sec.blocks);
        for block in &mut sec.blocks {
            mark_block_dirty(block);
        }
    }
    let out = serialize(&seeded)?;

    // v1 BLOCKER tripwire: a deep-lift off-by-one would emit a dangling charPr/paraPr/borderFill/
    // styleIDRef (build_synth_plan silently no-ops on out-of-range ids) or a wrong itemCnt — both
    // open as a Hancom "damaged file". Refuse to hand back such a package.
    let report = crate::export::validate_synthesis_safety(&out);
    if !report.ok {
        return Err(Error::Serialize(format!(
            "synthesized HWPX failed open-safety ({} issue(s)): {}",
            report.blocking.len(),
            report.blocking.join("; ")
        )));
    }
    Ok(out)
}

/// An embedded image part to emit: its BinData ref (which is ALSO the manifest item id and the
/// `<hc:img binaryItemIDRef>`), the zip part name (`Contents/BinData/{ref}.{kind}`), and the OWPML
/// media-type (Hancom's exact spelling: `image/png`, `image/bmp`, `image/jpg`, …).
struct ImageItem {
    bin_ref: String,
    href: String,
    media_type: String,
}

/// Collect the distinct embedded images actually referenced by `Inline::Image` across all sections
/// and table cells, paired with their `SemanticDoc::bin_data` bytes → the BinData parts to emit +
/// manifest items. Empty for HWPX-in (no `bin_data`) and for the v1 text/table lift.
fn collect_image_items(doc: &SemanticDoc) -> Vec<ImageItem> {
    fn walk(blocks: &[Block], used: &mut std::collections::BTreeSet<String>) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    for r in &p.runs {
                        for inl in &r.content {
                            match inl {
                                Inline::Image(im) => {
                                    used.insert(im.bin_ref.clone());
                                }
                                // SEAM D: images can live inside a note body — descend it.
                                Inline::Note(nr) => walk(&nr.body, used),
                                _ => {}
                            }
                        }
                    }
                }
                Block::Table(t) => {
                    for c in &t.cells {
                        walk(&c.blocks, used);
                    }
                    // #543 — 표 캡션 문단도 내보낸다.
                    if let Some(caption) = &t.caption {
                        walk(&caption.blocks, used);
                    }
                }
            }
        }
    }
    let mut used = std::collections::BTreeSet::new();
    for s in &doc.sections {
        walk(&s.blocks, &mut used);
        // HWPX 에서 파싱된(from_source) 머리말/꼬리말은 원본 XML 그대로 나가므로 여기서 세지 않는다.
        for d in s.decorations.iter().filter(|d| !d.from_source) {
            walk(&d.blocks, &mut used); // SEAM D: images in headers/footers
        }
    }
    doc.bin_data
        .iter()
        .filter(|b| used.contains(&b.bin_ref))
        .map(|b| ImageItem {
            // BinData parts live at the package root (matches Hancom: `BinData/image1.png`), which is
            // also the manifest href AND the zip entry name.
            bin_ref: b.bin_ref.clone(),
            href: format!("BinData/{}.{}", b.bin_ref, b.kind),
            media_type: image_media_type(&b.kind),
        })
        .collect()
}

/// OWPML media-type for an image extension, matching Hancom's spelling (note: `image/jpg`, not
/// `image/jpeg`).
fn image_media_type(kind: &str) -> String {
    match kind.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "bmp" => "image/bmp",
        "jpg" | "jpeg" => "image/jpg",
        "gif" => "image/gif",
        "tif" | "tiff" => "image/tiff",
        "wmf" => "image/wmf",
        "emf" => "image/emf",
        other => return format!("image/{other}"),
    }
    .to_string()
}

/// #421: empty the template's personal/dated document metadata (`creator` · `lastsaveby` ·
/// `CreatedDate` · `ModifiedDate` · `date`) in a from-scratch package's `content.hpf`, leaving each
/// `<opf:meta>` in place as an empty element — the same shape the template already uses for its
/// empty `subject`/`keyword`. Without this every converted document carried the template author's
/// account name and the template's creation date. Empty, not "now": the wasm target has no clock
/// and the output stays deterministic.
fn clear_template_metadata(hpf: &str) -> String {
    let mut s = hpf.to_string();
    for name in [
        "creator",
        "lastsaveby",
        "CreatedDate",
        "ModifiedDate",
        "date",
    ] {
        let open = format!("<opf:meta name=\"{name}\" content=\"text\">");
        if let Some(a) = s.find(&open) {
            if let Some(rel) = s[a..].find("</opf:meta>") {
                let end = a + rel + "</opf:meta>".len();
                s.replace_range(
                    a..end,
                    &format!("<opf:meta name=\"{name}\" content=\"text\"/>"),
                );
            }
        }
    }
    s
}

/// Register appended parts in `content.hpf`: each new section → a `<opf:item media-type=
/// "application/xml">` in `<opf:manifest>` + an `<opf:itemref>` in `<opf:spine>`; each image → a
/// manifest `<opf:item media-type="image/.." isEmbeded="1">` (images are NOT in the spine). Hrefs
/// are package-root-relative as Hancom writes them: `Contents/section1.xml`, `BinData/image1.png`.
fn patch_content_hpf(hpf: &str, sections: &[(String, String)], images: &[ImageItem]) -> String {
    let mut manifest = String::new();
    let mut spine = String::new();
    for (id, href) in sections {
        manifest.push_str(&format!(
            "<opf:item id=\"{id}\" href=\"{href}\" media-type=\"application/xml\"/>"
        ));
        spine.push_str(&format!("<opf:itemref idref=\"{id}\" linear=\"yes\"/>"));
    }
    for img in images {
        manifest.push_str(&format!(
            "<opf:item id=\"{}\" href=\"{}\" media-type=\"{}\" isEmbeded=\"1\"/>",
            img.bin_ref, img.href, img.media_type
        ));
    }
    let mut s = hpf.to_string();
    if let Some(p) = s.find("</opf:manifest>") {
        s.insert_str(p, &manifest);
    }
    if let Some(p) = s.find("</opf:spine>") {
        s.insert_str(p, &spine);
    }
    s
}

/// Recursively mark a block dirty so the append path ([`dirty_emit`]) emits it: a lifted paragraph
/// carries no `source` span (`source.is_none()`), so marking it dirty routes it through the
/// append-new branch rather than the in-place replace branch. For a table, mark the table and every
/// cell (and the cells' inner paragraphs) so the whole structure is (re-)emitted.
fn mark_block_dirty(block: &mut Block) {
    match block {
        Block::Paragraph(p) => p.dirty.mark(),
        Block::Table(t) => {
            t.dirty.mark();
            // The from-scratch path re-seeds `provenance.raw` with the Skeleton section, so any
            // original-XML span would point into the WRONG buffer — clear them so these tables
            // take the append lane, never a bogus in-place splice (issue 057 safety).
            t.src_span = None;
            for cell in &mut t.cells {
                cell.dirty.mark();
                cell.src_span = None;
                for cb in &mut cell.blocks {
                    mark_block_dirty(cb);
                }
            }
            // #543 — 캡션 블록은 표시하지 않는다: `emit_table` 이 고침 표지와 무관하게 모델에서 통째로 쓴다.
        }
    }
}

type IdxSet = std::collections::BTreeSet<usize>;

/// Collect the char_shape AND para_shape indices referenced by dirty content (paragraphs + cells).
fn collect_used_shapes(doc: &SemanticDoc, chars: &mut IdxSet, paras: &mut IdxSet) {
    // Collect EVERY char/para shape in an emitted block tree — cells AND note bodies are always
    // emitted in full, so they're walked unconditionally (SEAM D); a shape used only inside a note
    // would otherwise dangle its charPrIDRef and fail the validator.
    fn walk_all(blocks: &[Block], chars: &mut IdxSet, paras: &mut IdxSet) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    paras.insert(p.para_shape);
                    for r in &p.runs {
                        chars.insert(r.char_shape);
                        for inl in &r.content {
                            if let Inline::Note(nr) = inl {
                                walk_all(&nr.body, chars, paras);
                            }
                        }
                    }
                }
                Block::Table(t) => {
                    // #440: the holder <hp:p> the serializer synthesizes references this shape.
                    if let Some(h) = t.holder_para_shape {
                        paras.insert(h);
                    }
                    chars.extend(t.holder_char_shape);
                    for c in &t.cells {
                        walk_all(&c.blocks, chars, paras);
                    }
                    // #543 — 표 캡션 문단의 모양도 내보낸다.
                    if let Some(caption) = &t.caption {
                        walk_all(&caption.blocks, chars, paras);
                    }
                }
            }
        }
    }
    // Top-level: only DIRTY blocks are appended/emitted.
    for sec in doc.sections.iter().filter(|s| s.dirty.is_dirty()) {
        for b in &sec.blocks {
            // Frame-transparent (issue 060): a 1×1 wrapper's inner-table edit leaves the OUTER
            // table/cell clean, so gate on the RECURSIVE dirty predicate — else the wrapper's
            // emitted (spliced) inner cells reference shapes/borderFills we never collected.
            let emit = b.any_dirty();
            if emit {
                walk_all(std::slice::from_ref(b), chars, paras);
            }
        }
        // SEAM D: header/footer bodies we EMIT into the secPr — collect their shapes. HWPX 에서
        // 파싱된(from_source) 머리말은 원본 XML 로 그대로 나가니 새 풀 항목이 필요 없다.
        for d in sec.decorations.iter().filter(|d| !d.from_source) {
            walk_all(&d.blocks, chars, paras);
        }
    }
}

/// PASS 1: synthesize every header pool entry the dirty content needs (fonts → charPr → paraPr →
/// cell-shade borderFills), returning the fully-patched header.xml + the index→IDRef maps. All
/// header mutation happens here so the patches compose on one header string.
fn build_synth_plan(
    doc: &SemanticDoc,
    header_xml: Option<&str>,
    table_ref: Option<&str>,
) -> SynthPlan {
    let mut plan = SynthPlan::default();
    let Some(header0) = header_xml else {
        return plan;
    };

    // Read-only: the existing styles pool (so paragraphs can reference 바탕글/본문/개요 N by name).
    plan.style_map = synth::parse_styles(header0);
    // #356: original ids for pool-resolved shapes, used only by NEW (emitted) content.
    (plan.pool_char_ref, plan.pool_para_ref) = pool_origin_ids(doc);

    let mut chars = IdxSet::new();
    let mut paras = IdxSet::new();
    collect_used_shapes(doc, &mut chars, &mut paras);

    // Snapshot the default charPr/paraPr elements once (their content is stable across patching).
    let base_char = synth::default_char_pr(header0).map(str::to_string);
    let base_para = synth::default_para_pr(header0).map(str::to_string);

    let mut header = header0.to_string();
    let mut char_fragments = String::new();
    let mut char_count = 0;
    if let Some(base) = &base_char {
        let mut next_id = synth::max_pool_id(header0, "charProperties") + 1;
        for idx in chars {
            // Pool-resolved (HWPX #196): this shape came from the ORIGINAL header pool, not an edit.
            // Skip synthesis — the unedited run re-emits its original `charPrIDRef` (via
            // `Run::char_ref`), so it keeps ALL its sub-attrs instead of a lossy re-synthesized copy.
            if doc.hwpx_pool_char_shapes.contains(&idx) {
                continue;
            }
            // #481: a shape an edit DERIVED from a pool shape (`SemanticDoc::char_shape_derived`) is
            // the ROOT's own charPr with only the differing fields patched — not a re-synthesis from
            // the header's first charPr, which would swap in that charPr's size/font/장평 for whatever
            // the edit left unnamed (memory said one thing, the file another).
            let derived = doc.char_shape_derived.get(&idx).and_then(|root| {
                let root_id = doc.hwpx_pool_char_ids.get(root)?;
                let root_xml = synth::char_pr_by_id(header0, *root_id)?;
                Some((
                    doc.char_shapes.get(*root)?,
                    root_xml,
                    doc.char_shapes.get(idx)?,
                ))
            });
            if let Some((root_shape, root_xml, shape)) = derived {
                let font_changed =
                    shape.font_family != root_shape.font_family || shape.fonts != root_shape.fonts;
                let fontref = if !font_changed {
                    None
                } else if shape.fonts.iter().any(Option::is_some) {
                    let (h, fr) = synth::intern_fonts(&header, &shape.fonts, root_xml);
                    header = h;
                    Some(fr)
                } else if let Some(fam) = shape.font_family.as_deref() {
                    let (h, fr) = synth::intern_font(&header, fam);
                    header = h;
                    Some(fr)
                } else {
                    None
                };
                let frag =
                    synth::derive_char_pr(root_xml, next_id, root_shape, shape, fontref.as_deref());
                // One index per (root, value) already (the model interns derivations), so the only
                // reuse left is an equal existing pool entry — the root itself when nothing differs.
                if let Some(existing) =
                    synth::existing_equivalent_id(header0, "<hh:charPr ", "</hh:charPr>", &frag)
                {
                    plan.char_ref.insert(idx, existing);
                } else {
                    char_fragments.push_str(&frag);
                    plan.char_ref.insert(idx, next_id.to_string());
                    char_count += 1;
                    next_id += 1;
                }
                continue;
            }
            match doc.char_shapes.get(idx) {
                Some(s) if s.is_default() => {}
                Some(shape) => {
                    // Resolve fonts → fontfaces pool ids (mutates `header`). Per-script `fonts` (each
                    // script its own face) takes precedence; else a single `font_family` for all
                    // scripts; else inherit the base charPr's fontRef.
                    let fontref = if shape.fonts.iter().any(Option::is_some) {
                        let (h, fr) = synth::intern_fonts(&header, &shape.fonts, base);
                        header = h;
                        Some(fr)
                    } else if let Some(fam) = shape.font_family.as_deref() {
                        let (h, fr) = synth::intern_font(&header, fam);
                        header = h;
                        Some(fr)
                    } else {
                        None
                    };
                    let frag = synth::synthesize_char_pr(base, next_id, shape, fontref.as_deref());
                    // Dedup (#003): reuse an existing pool charPr identical modulo id.
                    if let Some(existing) =
                        synth::existing_equivalent_id(header0, "<hh:charPr ", "</hh:charPr>", &frag)
                    {
                        plan.char_ref.insert(idx, existing);
                    } else {
                        char_fragments.push_str(&frag);
                        plan.char_ref.insert(idx, next_id.to_string());
                        char_count += 1;
                        next_id += 1;
                    }
                }
                None => {}
            }
        }
    }
    header = synth::patch_pool(&header, "charProperties", &char_fragments, char_count);

    // 글머리표 — a paragraph shape that is not from this header (a converted .hwp) brings its own definition.
    let mut bullet_ids: Vec<(Bullet, String)> = synth::parse_bullets(header0)
        .into_iter()
        .map(|(id, bullet)| (bullet, id.to_string()))
        .collect();
    let mut bullet_fragments = String::new();
    let mut bullet_count = 0;
    let mut next_bullet_id = synth::max_pool_id(header0, "bullets") + 1;
    let mut synthesize_para = |base: &str, id: u64, shape: &ParaShape| {
        let frag = synth::synthesize_para_pr(base, id, shape);
        let Some(bullet) = shape.bullet.as_deref().filter(|b| b.mark().is_some()) else {
            return frag;
        };
        let known = bullet_ids.iter().find(|(def, _)| *def == bullet.def);
        let bullet_id = known.map(|(_, id)| id.clone()).unwrap_or_else(|| {
            let id = next_bullet_id.to_string();
            bullet_fragments.push_str(&synth::synthesize_bullet(next_bullet_id, &bullet.def));
            bullet_ids.push((bullet.def.clone(), id.clone()));
            bullet_count += 1;
            next_bullet_id += 1;
            id
        });
        synth::set_para_bullet(&frag, &bullet_id, bullet)
    };

    let mut para_fragments = String::new();
    let mut para_count = 0;
    if let Some(base) = &base_para {
        let mut next_id = synth::max_pool_id(header0, "paraProperties") + 1;
        // #483: derived fragments emitted in THIS pass, id-blanked → id (two derivations that come out
        // identical share one paraPr).
        let mut derived_seen: BTreeMap<String, String> = BTreeMap::new();
        for idx in paras {
            // Pool-resolved (HWPX #196): keep the paragraph's byte-verbatim `<hp:p>` open tag (its
            // original `paraPrIDRef`) instead of patching in a lossy re-synthesized paraPr.
            if doc.hwpx_pool_para_shapes.contains(&idx) {
                continue;
            }
            // #483 — `SetParagraphShape`: clone the BASE shape's own paraPr element and patch only the
            // requested attributes (numbering/tabs/borders/other break settings stay).
            if let Some(d) = doc.para_shape_derived.get(&idx) {
                if d.patch.align.is_some() || d.patch.line_spacing_pct.is_some() {
                    plan.relayout_para.insert(idx);
                }
                let orig_id = doc.hwpx_pool_para_ids.get(&d.base).map(u64::to_string);
                let base_xml = orig_id
                    .as_deref()
                    .and_then(|id| synth::para_pr_by_id(header0, id))
                    .or_else(|| match doc.para_shapes.get(d.base) {
                        Some(s) if !s.is_default() => Some(synthesize_para(base, 0, s)),
                        _ => Some(base.clone()),
                    });
                let Some(base_xml) = base_xml else { continue };
                let frag = synth::derive_para_pr(&base_xml, next_id, &d.patch);
                let blank = synth::set_attr(&frag, "id", "");
                let id = if orig_id.is_some() && blank == synth::set_attr(&base_xml, "id", "") {
                    // The patch restates the current values: keep the ORIGINAL id (byte-identical).
                    orig_id
                } else {
                    synth::existing_equivalent_id(header0, "<hh:paraPr ", "</hh:paraPr>", &frag)
                        .or_else(|| derived_seen.get(&blank).cloned())
                };
                let id = id.unwrap_or_else(|| {
                    para_fragments.push_str(&frag);
                    let id = next_id.to_string();
                    derived_seen.insert(blank, id.clone());
                    para_count += 1;
                    next_id += 1;
                    id
                });
                plan.para_ref.insert(idx, id);
                continue;
            }
            match doc.para_shapes.get(idx) {
                Some(s) if s.is_default() => {}
                Some(shape) => {
                    let frag = synthesize_para(base, next_id, shape);
                    // Dedup (#003): reuse an existing pool paraPr identical modulo id.
                    if let Some(existing) =
                        synth::existing_equivalent_id(header0, "<hh:paraPr ", "</hh:paraPr>", &frag)
                    {
                        plan.para_ref.insert(idx, existing);
                    } else {
                        para_fragments.push_str(&frag);
                        plan.para_ref.insert(idx, next_id.to_string());
                        para_count += 1;
                        next_id += 1;
                    }
                }
                None => {}
            }
        }
    }
    header = synth::add_bullets(&header, &bullet_fragments, bullet_count);
    header = synth::patch_pool(&header, "paraProperties", &para_fragments, para_count);

    // Cell/table borderFills (F2): clone the table's bordered fill, patch the four real edges
    // (style/width/color) + the fill per distinct combination. Shade-only combos degenerate to the
    // old "clone + fillBrush" output, so pre-F2 documents synthesize byte-identically.
    let mut bf_fragments = String::new();
    let mut bf_count = 0;
    let mut next_bf_id = synth::max_pool_id(header0, "borderFills") + 1;
    // A-6: with no table to borrow from, synthesize the default table borderFill (thin solid black,
    // no fill) once — it is the emitted tables' ref AND the clone base for per-cell synthesis below.
    let mut default_base: Option<String> = None;
    if table_ref.is_none() && emits_table(doc) && header0.contains("<hh:borderFills") {
        let template = plain_border_fill_template(header0);
        let frag = synth::synthesize_border_fill_full(
            &template,
            next_bf_id,
            &[Some(DEFAULT_TABLE_EDGE); 4],
            None,
            None,
        );
        let id = match synth::existing_equivalent_id(
            header0,
            "<hh:borderFill ",
            "</hh:borderFill>",
            &frag,
        ) {
            Some(existing) => existing,
            None => {
                bf_fragments.push_str(&frag);
                bf_count += 1;
                next_bf_id += 1;
                (next_bf_id - 1).to_string()
            }
        };
        plan.default_table_bf = Some(id);
        default_base = Some(frag);
    }
    let specs = collect_bf_specs(doc);
    if !specs.is_empty() {
        let base = table_ref
            .and_then(|id| synth::border_fill_by_id(header0, id))
            .or(default_base);
        if let Some(base) = base {
            let mut next_id = next_bf_id;
            for (key, spec) in specs {
                let frag = synth::synthesize_border_fill_full(
                    &base,
                    next_id,
                    &spec.borders,
                    spec.diagonal.as_ref(),
                    spec.shade,
                );
                // Dedup (#003): reuse an existing pool borderFill identical modulo id.
                if let Some(existing) = synth::existing_equivalent_id(
                    header0,
                    "<hh:borderFill ",
                    "</hh:borderFill>",
                    &frag,
                ) {
                    plan.bf_ref.insert(key, existing);
                } else {
                    bf_fragments.push_str(&frag);
                    plan.bf_ref.insert(key, next_id.to_string());
                    bf_count += 1;
                    next_id += 1;
                }
            }
        }
    }
    header = synth::patch_pool(&header, "borderFills", &bf_fragments, bf_count);

    if char_count > 0 || para_count > 0 || bf_count > 0 {
        plan.header_out = Some(header);
    }
    plan
}

/// A distinct borderFill the emitted content needs: real per-edge borders + optional diagonal and background.
#[derive(Clone)]
struct BfSpec {
    borders: [Option<CellEdge>; 4],
    diagonal: Option<CellDiagonal>,
    shade: Option<Color>,
}

/// The spec for a cell/table's border+diagonal+fill combination, or `None` when it carries none of them
/// (→ the emitter references the document's default table borderFill, the pre-F2 behavior).
fn bf_spec(
    borders: &[Option<CellEdge>; 4],
    diagonal: Option<CellDiagonal>,
    shade: Option<Color>,
) -> Option<BfSpec> {
    if borders.iter().all(Option::is_none) && diagonal.is_none() && shade.is_none() {
        return None;
    }
    Some(BfSpec {
        borders: *borders,
        diagonal,
        shade,
    })
}

/// [`bf_spec`] of a cell as the FILE holds it. The grid an unruled table is drawn with ([`Cell::borders_recovered`])
/// is not in the file and must not get there through one edited cell: that cell alone would then be ruled, and
/// the reopened table — no longer all bare — would lose every other line (#705).
fn cell_bf_spec(cell: &Cell) -> Option<BfSpec> {
    let mut borders = cell.borders;
    if cell.borders_recovered {
        for edge in borders.iter_mut().flatten() {
            edge.style = LineStyle::None;
        }
    }
    bf_spec(&borders, cell.diagonal, cell.shade_color)
}

/// Canonical, deterministic key for a [`BfSpec`] — computed from the SAME OWPML tokens the
/// synthesizer emits, so two specs that would synthesize identical XML share one pool entry.
fn bf_key(spec: &BfSpec) -> String {
    let edge = |e: &Option<CellEdge>| -> String {
        match e {
            None => "-".to_string(),
            Some(e) => format!(
                "{}:{}:{}",
                synth::border_type_token(e.style),
                synth::border_width_token(e.width_px),
                e.color.to_hex()
            ),
        }
    };
    format!(
        "L={}|R={}|T={}|B={}|D={}|F={}",
        edge(&spec.borders[0]),
        edge(&spec.borders[1]),
        edge(&spec.borders[2]),
        edge(&spec.borders[3]),
        spec.diagonal.map_or_else(
            || "-".to_string(),
            |d| format!(
                "{:?}:{}:{}",
                d.rays,
                synth::border_width_token(d.width_px),
                d.color.to_hex()
            )
        ),
        spec.shade
            .map(|c| c.to_hex())
            .unwrap_or_else(|| "-".to_string())
    )
}

/// Distinct border+fill combinations used by EMITTED content: dirty top-level tables (recursing
/// into nested tables and note bodies) + always-emitted decoration (header/footer) bodies —
/// mirroring [`collect_used_shapes`]'s gating so every emitted `borderFillIDRef` resolves.
fn collect_bf_specs(doc: &SemanticDoc) -> BTreeMap<String, BfSpec> {
    fn walk(blocks: &[Block], out: &mut BTreeMap<String, BfSpec>) {
        for b in blocks {
            match b {
                Block::Table(t) => {
                    if let Some(spec) = bf_spec(&t.borders, None, None) {
                        out.insert(bf_key(&spec), spec);
                    }
                    for c in t.cells.iter().filter(|c| c.active) {
                        if let Some(spec) = cell_bf_spec(c) {
                            out.insert(bf_key(&spec), spec);
                        }
                        walk(&c.blocks, out);
                    }
                    // #543 — 캡션 안 표의 테두리 · 음영도 모은다(roundtrip_pages
                    // `a_caption_tables_borders_survive_conversion`).
                    if let Some(caption) = &t.caption {
                        walk(&caption.blocks, out);
                    }
                }
                Block::Paragraph(p) => {
                    for r in &p.runs {
                        for inl in &r.content {
                            if let Inline::Note(nr) = inl {
                                walk(&nr.body, out);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for sec in doc.sections.iter().filter(|s| s.dirty.is_dirty()) {
        for b in &sec.blocks {
            // Frame-transparent (issue 060): a 1×1 wrapper's inner-table edit leaves the OUTER
            // table/cell clean, so gate on the RECURSIVE dirty predicate — else the wrapper's
            // emitted (spliced) inner cells reference shapes/borderFills we never collected.
            let emit = b.any_dirty();
            if emit {
                walk(std::slice::from_ref(b), &mut out);
            }
        }
        for d in sec.decorations.iter().filter(|d| !d.from_source) {
            walk(&d.blocks, &mut out);
        }
    }
    out
}

/// A-6: the edge a table gets when the document has no table to borrow a borderFill from — the
/// thin solid black line (0.12 mm) Hancom gives a new table by default.
const DEFAULT_TABLE_EDGE: CellEdge = CellEdge {
    color: Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    },
    style: hwp_model::document::LineStyle::Solid,
    width_px: 0.5,
};

/// A-6: a borderFill element to clone for the default table fill — the first pool entry WITHOUT a
/// real background (so the clone carries no stray fill), else a built-in Hancom-shaped entry.
fn plain_border_fill_template(header: &str) -> String {
    let mut idx = 0;
    while let Some(p) = header[idx..].find("<hh:borderFill ") {
        let start = idx + p;
        let Some(rel) = header[start..].find("</hh:borderFill>") else {
            break;
        };
        let end = start + rel + "</hh:borderFill>".len();
        let elem = &header[start..end];
        let face = elem
            .find("faceColor=\"")
            .map(|i| &elem[i + 11..i + 11 + elem[i + 11..].find('"').unwrap_or(0)]);
        if face.is_none_or(|f| f == "none")
            && !elem.contains("<hc:gradation")
            && !elem.contains("<hc:imgBrush")
        {
            // Drop an empty `faceColor="none"` brush too — the default table fill has no background.
            let mut e = elem.to_string();
            if let (Some(a), Some(b)) = (e.find("<hc:fillBrush"), e.find("</hc:fillBrush>")) {
                e.replace_range(a..b + "</hc:fillBrush>".len(), "");
            }
            return e;
        }
        idx = end;
    }
    "<hh:borderFill id=\"0\" threeD=\"0\" shadow=\"0\" centerLine=\"NONE\" breakCellSeparateLine=\"0\">\
<hh:slash type=\"NONE\" Crooked=\"0\" isCounter=\"0\"/><hh:backSlash type=\"NONE\" Crooked=\"0\" isCounter=\"0\"/>\
<hh:leftBorder type=\"NONE\" width=\"0.1 mm\" color=\"#000000\"/><hh:rightBorder type=\"NONE\" width=\"0.1 mm\" color=\"#000000\"/>\
<hh:topBorder type=\"NONE\" width=\"0.1 mm\" color=\"#000000\"/><hh:bottomBorder type=\"NONE\" width=\"0.1 mm\" color=\"#000000\"/>\
<hh:diagonal type=\"SOLID\" width=\"0.1 mm\" color=\"#000000\"/></hh:borderFill>"
        .to_string()
}

/// Whether the EMITTED content contains any table (top-level, nested, in a note body or a
/// decoration) — the same gating as [`collect_bf_specs`], so a default table borderFill is only
/// synthesized when some emitted `<hp:tbl>`/`<hp:tc>` can reference it.
fn emits_table(doc: &SemanticDoc) -> bool {
    fn walk(blocks: &[Block]) -> bool {
        blocks.iter().any(|b| match b {
            Block::Table(_) => true,
            Block::Paragraph(p) => p
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .any(|i| matches!(i, Inline::Note(nr) if walk(&nr.body))),
        })
    }
    doc.sections
        .iter()
        .filter(|s| s.dirty.is_dirty())
        .any(|sec| {
            sec.blocks
                .iter()
                .any(|b| b.any_dirty() && walk(std::slice::from_ref(b)))
                || sec
                    .decorations
                    .iter()
                    .filter(|d| !d.from_source)
                    .any(|d| walk(&d.blocks))
        })
}

/// #701 · #360 — the section's page-number controls, brought in line with the model once
/// everything else is written: an edited number replaces every position control of the file by one at the
/// section's start; a converted section's bare `<hp:pageNum/>` (written where its paragraph is — [`page_mark_xml`])
/// gets its attributes.
fn finish_page_controls(xml: String, sec: &Section) -> String {
    let converted = sec.provenance.source == Some(SourceFormat::Hwp5);
    let mut s = xml;
    if let Some(PageNumberEdit::Set { look, start }) = sec.page_number_edit {
        s = remove_controls(&s, |el, _| is_page_num(el));
        if start.is_some() {
            // The restart of the section's first paragraph gives way; one in a cell of it does not.
            let open = s
                .find("<hp:p ")
                .and_then(|p| Some(p + s[p..].find('>')? + 1));
            let end = open.and_then(|p| paragraph_close_at(&s, p));
            let (head, rest) = s.split_at(end.unwrap_or(0));
            let head = remove_controls(head, |el, nested| {
                !nested && el.starts_with("<hp:newNum") && first_attr(el, "numType") == Some("PAGE")
            });
            s = format!("{head}{rest}");
            if let Some(p) = s.find("<hp:startNum ") {
                let end = p + s[p..].find('>').map_or(0, |i| i + 1);
                let el = synth::set_attr(&s[p..end], "page", "0");
                s.replace_range(p..end, &el);
            }
        }
        insert_page_number(&mut s, &look, start);
    } else if sec.page_number_edit == Some(PageNumberEdit::Remove) {
        s = remove_controls(&s, |el, _| is_page_num(el));
    } else if s.contains(BARE_PAGE_NUM) {
        let xml = sec
            .page_number
            .map(|look| format!("<hp:ctrl>{}</hp:ctrl>", page_num_xml(&look)));
        s = s.replace(BARE_PAGE_NUM, &xml.unwrap_or_default());
    } else if let Some(look) = sec.page_number.filter(|_| converted) {
        insert_page_number(&mut s, &look, None);
    }
    s
}

fn deco_tag(kind: DecoKind) -> &'static str {
    match kind {
        DecoKind::Header => "header",
        DecoKind::Footer => "footer",
    }
}

fn apply_page_type(apply: ApplyPage) -> &'static str {
    match apply {
        ApplyPage::Both => "BOTH",
        ApplyPage::Even => "EVEN",
        ApplyPage::Odd => "ODD",
    }
}

fn is_page_num(tag: &str) -> bool {
    tag.starts_with("<hp:pageNum ") || tag.starts_with("<hp:pageNum/") || tag == "<hp:pageNum>"
}

/// What [`page_mark_xml`] writes for a position control: the look is the section's, filled in at the end.
const BARE_PAGE_NUM: &str = "<hp:ctrl><hp:pageNum/></hp:ctrl>";

/// A paragraph's page-number control, for a paragraph written from the model.
fn page_mark_xml(mark: &PageNumberMark) -> String {
    match mark {
        PageNumberMark::Show => BARE_PAGE_NUM.to_string(),
        PageNumberMark::Restart(n) => format!("<hp:ctrl>{}</hp:ctrl>", new_page_num_xml(*n)),
        PageNumberMark::Hide => "<hp:ctrl><hp:pageHiding hideHeader=\"0\" hideFooter=\"0\" hideMasterPage=\"0\" hideBorder=\"0\" hideFill=\"0\" hidePageNum=\"1\"/></hp:ctrl>".to_string(),
    }
}

fn page_num_xml(look: &PageNumberDecoration) -> String {
    use PageNumberFormat as F;
    use PageNumberPosition as P;
    let pos = match look.position {
        P::None => "NONE",
        P::TopLeft => "TOP_LEFT",
        P::TopCenter => "TOP_CENTER",
        P::TopRight => "TOP_RIGHT",
        P::BottomLeft => "BOTTOM_LEFT",
        P::BottomCenter => "BOTTOM_CENTER",
        P::BottomRight => "BOTTOM_RIGHT",
        P::OutsideTop => "OUTSIDE_TOP",
        P::OutsideBottom => "OUTSIDE_BOTTOM",
        P::InsideTop => "INSIDE_TOP",
        P::InsideBottom => "INSIDE_BOTTOM",
    };
    let format = match look.format {
        F::Digit => "DIGIT",
        F::CircledDigit => "CIRCLED_DIGIT",
        F::RomanUpper => "ROMAN_CAPITAL",
        F::RomanLower => "ROMAN_SMALL",
        F::LatinUpper => "LATIN_CAPITAL",
        F::LatinLower => "LATIN_SMALL",
    };
    let side = look
        .dash
        .map(|c| xml_escape(&c.to_string()))
        .unwrap_or_default();
    format!("<hp:pageNum pos=\"{pos}\" formatType=\"{format}\" sideChar=\"{side}\"/>")
}

fn new_page_num_xml(n: std::num::NonZeroU16) -> String {
    format!("<hp:newNum num=\"{n}\" numType=\"PAGE\"/>")
}

/// Put the position control (and a new first number) where Hangul keeps them: in the run that carries the
/// section definition, after the column setup.
fn insert_page_number(
    s: &mut String,
    look: &PageNumberDecoration,
    start: Option<std::num::NonZeroU16>,
) {
    let Some(at) = section_controls_at(s) else {
        return;
    };
    let mut xml = format!("<hp:ctrl>{}</hp:ctrl>", page_num_xml(look));
    if let Some(n) = start {
        xml.push_str(&format!("<hp:ctrl>{}</hp:ctrl>", new_page_num_xml(n)));
    }
    s.insert_str(at, &xml);
}

/// Where a section's own controls go: after its definition and column setup, or — a file without one — at the
/// start of its first run.
fn section_controls_at(s: &str) -> Option<usize> {
    const CLOSE: &str = "</hp:secPr>";
    if let Some(p) = s.find(CLOSE) {
        return Some(after_col_pr_ctrl(s, p + CLOSE.len()));
    }
    let run = s.find("<hp:run>").or_else(|| s.find("<hp:run "))?;
    let end = run + s[run..].find('>')? + 1;
    (!s[run..end].ends_with("/>")).then_some(end)
}

/// Cut every element `gone` names (it gets the open tag, and whether that sits in a `<hp:subList>` — a cell, a
/// header), and the `<hp:ctrl>` around it when that held nothing else.
fn remove_controls(s: &str, gone: impl Fn(&str, bool) -> bool) -> String {
    const OPEN: &str = "<hp:ctrl>";
    const CLOSE: &str = "</hp:ctrl>";
    let mut out = String::with_capacity(s.len());
    let mut from = 0;
    let mut at = 0;
    let mut lists = 0usize;
    while let Some(p) = s[at..].find('<').map(|i| at + i) {
        if s[p..].starts_with("</hp:subList>") {
            lists = lists.saturating_sub(1);
        }
        let Some(tag_end) = s[p..].find('>').map(|i| p + i + 1) else {
            break;
        };
        at = tag_end;
        let tag = &s[p..tag_end];
        if tag.starts_with("<hp:subList") && !tag.ends_with("/>") {
            lists += 1;
        }
        let name = tag[1..].split([' ', '>', '/']).next().unwrap_or_default();
        if !gone(tag, lists > 0) {
            continue;
        }
        let mut end = tag_end;
        if !tag.ends_with("/>") {
            let close = format!("</{name}>");
            match s[tag_end..].find(&close) {
                Some(i) => end = tag_end + i + close.len(),
                None => continue,
            }
        }
        let mut start = p;
        if s[from..start].ends_with(OPEN) && s[end..].starts_with(CLOSE) {
            start -= OPEN.len();
            end += CLOSE.len();
        }
        out.push_str(&s[from..start]);
        from = end;
        at = end;
    }
    out.push_str(&s[from..]);
    out
}

/// The section's first paragraph was deleted and every paragraph left is new: [`apply_removed_spans`] had none to
/// move the section definition to and kept it in an empty one, which would reopen as a blank line. Move it into
/// the paragraph after it, now that that one is written.
fn rehome_section_start(xml: &str, sec: &Section) -> Option<String> {
    let raw = std::str::from_utf8(sec.provenance.raw.as_deref()?).ok()?;
    let secpr = raw.find("<hp:secPr")?;
    sec.removed_spans
        .iter()
        .find(|(a, b)| *a <= secpr && secpr < *b)?;
    let a = xml.find("<hp:p ")?;
    let body = a + xml[a..].find('>')? + 1;
    let b = paragraph_close_at(xml, body)? + "</hp:p>".len();
    let (run_open, controls) = secpr_run(&xml[a..b])?;
    let run = format!("{run_open}{controls}<hp:t></hp:t></hp:run>");
    if xml[body..b] != format!("{run}</hp:p>") || !xml[b..].starts_with("<hp:p ") {
        return None;
    }
    let next = b + xml[b..].find('>')? + 1;
    Some(format!(
        "{}{}{run}{}",
        &xml[..a],
        &xml[b..next],
        &xml[next..]
    ))
}

/// [`patch_section_blocks`], then the page-number controls ([`finish_page_controls`]).
fn patch_section_xml(
    orig: &[u8],
    sec: &Section,
    table_ref: Option<&str>,
    plan: &SynthPlan,
) -> Vec<u8> {
    let xml = patch_section_blocks(orig, sec, table_ref, plan);
    match String::from_utf8(xml) {
        Ok(xml) => {
            let xml = match rehome_section_start(&xml, sec) {
                Some(rehomed) => rehomed,
                None => xml,
            };
            finish_page_controls(xml, sec).into_bytes()
        }
        Err(e) => e.into_bytes(),
    }
}

/// Surgically append new (dirty) paragraphs to a section's original XML, before its root
/// close tag — existing content stays byte-identical (round-trip-safe).
///
/// The appended `<hp:p>` must be Hancom-acceptable: a unique `id`, the standard
/// `pageBreak/columnBreak/merged` attrs, and VALID `paraPrIDRef`/`charPrIDRef` that exist in
/// the header pools — so we reuse the refs of the section's last existing paragraph/run rather
/// than guess. (linesegarray is intentionally omitted; Hancom recomputes layout on open.)
fn patch_section_blocks(
    orig: &[u8],
    sec: &Section,
    table_ref: Option<&str>,
    plan: &SynthPlan,
) -> Vec<u8> {
    let original = String::from_utf8_lossy(orig).into_owned();

    // (1) IN-PLACE EDITS: dirty *simple* paragraphs that carry a source byte-span → replace their
    // run content while keeping the original `<hp:p …>` open tag verbatim. Apply in DESCENDING
    // start order so earlier byte offsets remain valid as we splice.
    let mut edits: Vec<(usize, usize, String)> = sec
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => {
                let src = p.source.as_ref()?;
                if !(p.dirty.is_dirty() && src.span.1 <= original.len()) {
                    return None;
                }
                let orig = &original[src.span.0..src.span.1];
                // Simple paragraph → rebuild runs. Structural paragraph → keep the body verbatim
                // and patch only the open tag (SetParaPr/ApplyStyle; body edits are refused upstream).
                // DEFENSE-IN-DEPTH: `reemit_paragraph` keeps only `Inline::Text`, so any verbatim
                // `Inline::Raw` (shape/chart/OLE/textbox) it sees would be SILENTLY dropped. The
                // `simple` flag is meant to exclude such paragraphs, but it's a parse-time proxy
                // decoupled from the actual run content — so guard the rebuild on Raw directly and
                // keep the body byte-verbatim (open-tag-only) when any Raw is present, never lose it.
                //
                // Widened with the objects the HWPX parser now reads (수식/필드/각주/그림): each is
                // an inline `reemit_paragraph` would filter out, so a paragraph carrying one must
                // keep its body byte-verbatim. `simple` already excludes them all (every one of those
                // tags marks the paragraph non-simple at parse time) — this is the belt to that
                // suspenders, since `simple` is a parse-time proxy an op could in principle desync.
                let has_object = p.runs.iter().flat_map(|r| &r.content).any(|i| {
                    matches!(
                        i,
                        Inline::Raw(_)
                            | Inline::Equation(_)
                            | Inline::Chart(_)
                            | Inline::Image(_)
                            | Inline::Note(_)
                            | Inline::FieldBegin(_)
                            | Inline::FieldEnd(_)
                            | Inline::Bookmark(_)
                            | Inline::Shape(_)
                    )
                });
                // #483 — only the open tag changed (`SetParagraphShape` on an untouched body).
                let shape_only = src.shape_edit_runs == Some(p.runs_fingerprint());
                let xml = if shape_only {
                    reemit_paragraph_shape_only(orig, p, plan)
                } else if let Some(xml) = reemit_paragraph_among_elements(&original, src, p, plan) {
                    xml
                } else if src.simple && !has_object {
                    reemit_paragraph(orig, p, plan)
                } else if let Some(xml) = reemit_paragraph_text_zone(orig, src, p, plan) {
                    // W4.2: structural paragraph (secPr 호스트/개체 문단) — splice ONLY its text-run
                    // byte range; secPr/ctrl/pic and every other byte around it ride verbatim.
                    xml
                } else {
                    reemit_paragraph_open_only(orig, p, plan)
                };
                let xml = fit_pics(&xml, p).unwrap_or(xml);
                Some((src.span.0, src.span.1, xml))
            }
            _ => None,
        })
        .collect();
    // (1b) IN-PLACE TABLE EDITS (issue 057): a dirty table parsed from THIS section's XML carries
    // its original `<hp:tbl>` byte span — re-emit it at that anchor (per-cell surgery when the
    // structure is unchanged, whole-table replacement otherwise) instead of appending a copy at
    // the section end while the stale original stayed in place.
    let (tbl_edits, tables_in_place) = table_inplace_edits(&original, sec, &edits, table_ref, plan);
    edits.extend(tbl_edits);

    // (1d) DELETIONS (#342): cut the byte spans of blocks an op removed out of the original XML.
    // Runs after the in-place lanes (it may fold a deleted table into its host paragraph's edit) and
    // BEFORE the anchor plan (an insertion must never land inside a deleted span).
    apply_removed_spans(&original, sec, &mut edits);

    // (1e) #483 TABLE PLACEMENT (`SetTableProps`) on PARSED tables — see `apply_table_props`.
    apply_table_props(&original, sec, &mut edits);

    // (3) APPENDED blocks (dirty, source=None) → emit + inject. Tables already re-emitted in place
    // (1b) are excluded — appending them too would duplicate (issue 057). Sequence-aware (like
    // emit_blocks): a pure table-anchor paragraph is elided and its forced page break rides on the
    // next table's wrapper <hp:p> (issue 054). Collected BEFORE the splices below because the anchor
    // plan (1c) needs the block list while the byte offsets are still ORIGINAL-relative.
    let mut dirty: Vec<(usize, EmitBlock)> = Vec::new();
    let mut pending_pb = false;
    let mut pending_marks = String::new(); // page-number controls of a dropped anchor paragraph (#360)
    let mut hosted = 0; // tables already written in their paragraph
    for (bi, b) in sec.blocks.iter().enumerate() {
        if hosted > 0 {
            hosted -= 1;
            continue;
        }
        if tables_in_place.contains(&bi) {
            continue;
        }
        if !dirty_appended(b) {
            continue;
        }
        if let Some((para, tables)) = host_paragraph(&sec.blocks, bi) {
            dirty.push((bi, para));
            hosted = tables;
            continue;
        }
        if let Block::Paragraph(p) = b {
            if is_pure_table_anchor(p) {
                pending_pb |= p.page_break_before;
                pending_marks.extend(p.page_number_marks.iter().map(page_mark_xml));
                continue;
            }
        }
        let mut eb = project_block(b);
        if let EmitBlock::Table(t) = &mut eb {
            t.page_break = std::mem::take(&mut pending_pb);
            t.holder_marks = std::mem::take(&mut pending_marks);
            t.take_dropped_anchor(&sec.blocks, bi);
        }
        dirty.push((bi, eb));
    }

    // (1c) NEW PARAGRAPHS AT THEIR DOCUMENT POSITION (W4.1 — 057 표 레인의 문단 판): a paragraph
    // born mid-document (`Op::SplitParagraph` 의 꼬리 / `InsertParagraphAt`) carries no source span,
    // so the append lane below used to inject it at the SECTION END — the saved .hwpx then read back
    // in the wrong order. Anchor each such paragraph to its NEIGHBOUR's span instead and splice a
    // placeholder there; the emit loop fills each placeholder with that paragraph's XML. Anchorless
    // (from-scratch section) or unsafe anchors keep the legacy end-append fallback.
    let anchors = anchor_new_paragraphs(&original, sec, &dirty, &edits);
    edits.extend(anchors.splices.iter().map(|(at, m)| (*at, *at, m.clone())));

    // Descending start; on a shared start the WIDER splice first, so an insertion placeholder at
    // `at` is not swallowed by a deletion `[at, e)` applied after it (#342).
    edits.sort_by_key(|e| (std::cmp::Reverse(e.0), std::cmp::Reverse(e.1)));
    let mut s = original;
    for (start, end, xml) in &edits {
        s.replace_range(*start..*end, xml);
    }

    // (2) PAGE EDIT (#005): patch secPr in place (string-search → robust after the splices above).
    if sec.page_edited {
        s = synth::patch_page(&s, &sec.page);
    }

    // (2.1) #701 — a header or footer of the file that an edit replaced or took away.
    for (kind, apply) in &sec.removed_decorations {
        let open = format!("<hp:{} ", deco_tag(*kind));
        s = remove_controls(&s, |el, _| {
            el.starts_with(&open)
                && first_attr(el, "applyPageType").unwrap_or("BOTH") == apply_page_type(*apply)
        });
    }

    if dirty.is_empty() && !sec.decorations.iter().any(|d| !d.from_source) {
        // Edits / page already applied (or nothing changed) — no append needed.
        return s.into_bytes();
    }

    let base_para_ref = last_attr(&s, "paraPrIDRef").unwrap_or("0").to_string();
    let plain_ref = last_attr(&s, "charPrIDRef").unwrap_or("0").to_string();
    let base_para_ref: &str = &base_para_ref;
    let plain_ref_owned = plain_ref.clone();
    // Resolve a run's interned char_shape index → charPrIDRef (synthesized id, or the plain ref).
    let cref = |idx: usize| plan.char_id(idx).unwrap_or_else(|| plain_ref_owned.clone());
    // …and a paragraph's para_shape index → paraPrIDRef (synthesized id, or the base ref). Used by
    // cell/note-body paragraphs so their real line-spacing/문단간격 survive (054).
    let base_para_owned = base_para_ref.to_string();
    let pref = |idx: usize| plan.para_id(idx).unwrap_or_else(|| base_para_owned.clone());
    let body_ctx = BodyCtx {
        cref: &cref,
        pref: &pref,
        base_para_ref,
        plain_ref: &plain_ref,
        bf: table_ref.unwrap_or("1"),
        bf_ref: &plan.bf_ref,
        wide_blank_is_element: plan.wide_blank_is_element,
    };
    let mut next_id = max_id(&s) + 1;

    // (2.5) HEADERS/FOOTERS: splice each as a <hp:ctrl><hp:header|footer><hp:subList>body</…> right
    // after </hp:secPr> (the secPr-carrier run) — additive, only when the section has decorations
    // WE must emit. ⚠️ `from_source` (HWPX 파서가 이 섹션 XML 에서 읽어온 것)은 건너뛴다 — 원본
    // 바이트가 이미 그 `<hp:header>` 를 담고 있어서 다시 끼우면 머리말이 **중복**된다(편집으로
    // 섹션이 dirty 가 되는 순간 터졌을 회귀).
    if sec.decorations.iter().any(|d| !d.from_source) {
        if let Some(at) = section_controls_at(&s) {
            let mut deco = String::new();
            for d in sec.decorations.iter().filter(|d| !d.from_source) {
                let (tag, apply) = (deco_tag(d.kind), apply_page_type(d.apply));
                let body: Vec<EmitBlock> = emit_blocks(&d.blocks);
                let did = next_id;
                next_id += 1;
                deco.push_str(&format!(
                    "<hp:ctrl><hp:{tag} id=\"{did}\" applyPageType=\"{apply}\"><hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"TOP\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">"
                ));
                emit_cell_content(&mut deco, &body, &body_ctx, &mut next_id);
                deco.push_str(&format!("</hp:subList></hp:{tag}></hp:ctrl>"));
            }
            s.insert_str(at, &deco);
        }
    }

    // FROM-SCRATCH stub merge (054): the Skeleton's section base is a lone EMPTY <hp:p> carrying
    // the mandatory secPr. Appending ALL content after it leaves a spurious blank first LINE per
    // section on reopen, and makes a leading forced page break — a no-op at section start in the
    // original — fire AFTER the stub (+1 page). Hancom's own convention is that the first paragraph
    // carries the secPr *and* the first real content, so we splice the first emitted block's body
    // into the stub and transplant its open-tag attrs. Only for from-scratch sections (provenance
    // Hwp5); an HWPX-in section's first paragraph is real content and stays byte-identical.
    let merge_stub = sec.provenance.source == Some(SourceFormat::Hwp5);

    let mut inject = String::new();
    for (i, (bi, block)) in dirty.iter().enumerate() {
        let mut piece = String::new();
        match block {
            EmitBlock::Para {
                para_shape,
                style,
                runs,
                page_break,
                ..
            } => {
                // Resolve a named style (if any): styleIDRef + the style's default para/char refs.
                let style_ref = style.as_deref().and_then(|n| plan.style_map.get(n));
                let style_id = style_ref.map(|s| s.id.as_str()).unwrap_or("0");
                // paraPrIDRef: synthesized shape overrides the style's paraPr overrides the base.
                let para_ref = plan
                    .para_ref
                    .get(para_shape)
                    .cloned()
                    .or_else(|| style_ref.map(|s| s.para_pr.clone()))
                    // #356: a pool shape (inherited by a new paragraph) → its ORIGINAL id. After
                    // the style: a named style's paraPr is an explicit request that wins.
                    .or_else(|| plan.pool_para_ref.get(para_shape).cloned())
                    .unwrap_or_else(|| base_para_ref.to_string());
                // a run with no synthesized charPr falls back to the style's charPr, else plain.
                let char_fallback = style_ref
                    .map(|s| s.char_pr.clone())
                    .unwrap_or_else(|| plain_ref.to_string());
                let resolve =
                    |idx: usize| plan.char_id(idx).unwrap_or_else(|| char_fallback.clone());
                let ctx = BodyCtx {
                    cref: &resolve,
                    pref: &pref,
                    base_para_ref,
                    plain_ref: &plain_ref,
                    bf: table_ref.unwrap_or("1"),
                    bf_ref: &plan.bf_ref,
                    wide_blank_is_element: plan.wide_blank_is_element,
                };
                let pid = next_id;
                next_id += 1;
                emit_paragraph(
                    &mut piece,
                    pid,
                    &para_ref,
                    style_id,
                    runs,
                    *page_break,
                    &ctx,
                    &mut next_id,
                );
            }
            EmitBlock::Table(tbl) => {
                // A table lives inside a wrapping <hp:p><hp:run>…</hp:run></hp:p>.
                let pid = next_id;
                let tid = next_id + 1;
                next_id += 2;
                let pb = if tbl.page_break { "1" } else { "0" };
                // #440: the holder's own shape (fixed at insert) — never the section's last ref,
                // which moves with unrelated edits.
                let holder_ref = tbl
                    .holder_para
                    .and_then(|i| plan.para_id(i))
                    .unwrap_or_else(|| base_para_ref.to_string());
                piece.push_str(&format!(
                    "<hp:p id=\"{pid}\" paraPrIDRef=\"{holder_ref}\" styleIDRef=\"0\" pageBreak=\"{pb}\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"{}\">",
                    tbl.holder_char.map_or_else(|| plain_ref.to_string(), &cref)
                ));
                piece.push_str(&tbl.holder_marks);
                emit_table(&mut piece, tid, tbl, &body_ctx, &mut next_id);
                piece.push_str("<hp:t></hp:t></hp:run></hp:p>");
            }
            EmitBlock::Image {
                image,
                para_shape,
                char_shape,
            } => {
                let pid = next_id;
                let picid = next_id + 1;
                next_id += 2;
                emit_pic(
                    &mut piece,
                    pid,
                    picid,
                    image,
                    &pref(*para_shape),
                    &cref(*char_shape),
                );
            }
            EmitBlock::Equation(eq) => {
                let pid = next_id;
                let eqid = next_id + 1;
                next_id += 2;
                emit_equation(&mut piece, pid, eqid, eq, base_para_ref, &plain_ref);
            }
        }
        if i == 0 && merge_stub && merge_first_block_into_stub(&mut s, &piece) {
            continue;
        }
        // (1c) 앵커가 잡힌 새 문단은 자기 자리(placeholder)로 — 섹션 끝 append 가 아니라.
        if let Some(mark) = anchors.marks.get(bi) {
            if let Some(pos) = s.find(mark.as_str()) {
                s.replace_range(pos..pos + mark.len(), &piece);
                continue;
            }
        }
        inject.push_str(&piece);
    }
    // 남은 placeholder 는 반드시 지운다 — 마커가 저장 바이트에 새면 한/글이 못 여는 XML 이 된다
    // (스텁 병합 등 예외 경로에서만 남는다).
    for mark in anchors.marks.values() {
        if let Some(pos) = s.find(mark.as_str()) {
            s.replace_range(pos..pos + mark.len(), "");
        }
    }

    match s.rfind("</") {
        Some(pos) => {
            let mut o = String::with_capacity(s.len() + inject.len());
            o.push_str(&s[..pos]);
            o.push_str(&inject);
            o.push_str(&s[pos..]);
            o.into_bytes()
        }
        None => orig.to_vec(),
    }
}

/// Where a header/footer ctrl goes in the secPr-carrier run (#358): AFTER the column ctrl that
/// immediately follows `</hp:secPr>`. Hancom always writes `secPr → <hp:ctrl><hp:colPr/></hp:ctrl>`
/// and only then the 머리말/꼬리말 ctrls; splicing them between secPr and colPr (the old behaviour)
/// made Hancom lay the section out with default margins — tables clipped at the right page edge.
/// `at` is the byte offset just past `</hp:secPr>`; returned unchanged when no colPr ctrl follows.
fn after_col_pr_ctrl(s: &str, at: usize) -> usize {
    let rest = &s[at..];
    let trimmed = rest.trim_start();
    let lead = rest.len() - trimmed.len();
    if !trimmed.starts_with("<hp:ctrl>") {
        return at;
    }
    let inner = trimmed["<hp:ctrl>".len()..].trim_start();
    if !inner.starts_with("<hp:colPr") {
        return at;
    }
    match trimmed.find("</hp:ctrl>") {
        Some(end) => at + lead + end + "</hp:ctrl>".len(),
        None => at,
    }
}

/// Turn the section's delete tombstones ([`Section::removed_spans`], recorded by `Op::DeleteBlock`)
/// into splices on the ORIGINAL section XML (#342). Without this a deleted block's bytes were copied
/// verbatim and the paragraph/table came back on reopen.
///
/// Rules (every one degrades to "keep the bytes", never a bad splice or a panic):
/// - a stale span (out of bounds / not a char boundary / not addressing `<hp:p` or `<hp:tbl`) is ignored;
/// - a span that CONTAINS a surviving block's span is ignored — deleting a table's host paragraph while
///   the table survives must not delete the table ("사용자 콘텐츠 삭제 금지");
/// - nested tombstones coalesce (deleting a table AND its host = cut the host once);
/// - a deleted TABLE inside a SURVIVING host paragraph is cut out of that host, whose stale
///   `<hp:linesegarray>` layout cache (sized for the table) is dropped; an edit already re-emitting
///   the host is patched instead of adding an overlapping splice;
/// - a paragraph carrying the section's `<hp:secPr>` never takes the page setup with it: the secPr run
///   (secPr + following `<hp:ctrl>`s) moves onto the next surviving paragraph (Hancom's own shape), or,
///   with no usable neighbour, the paragraph shrinks to that run alone.
fn apply_removed_spans(original: &str, sec: &Section, edits: &mut Vec<(usize, usize, String)>) {
    if sec.removed_spans.is_empty() {
        return;
    }
    let valid = |(a, b): (usize, usize)| {
        a < b
            && b <= original.len()
            && original.is_char_boundary(a)
            && original.is_char_boundary(b)
            && (original[a..].starts_with("<hp:p ")
                || original[a..].starts_with("<hp:p>")
                || original[a..].starts_with("<hp:tbl"))
    };
    // Surviving top-level spans: paragraphs' `<hp:p>` and tables' `<hp:tbl>`.
    let mut survivors: Vec<(usize, usize)> = Vec::new();
    for b in &sec.blocks {
        match b {
            Block::Paragraph(p) => {
                if let Some(src) = &p.source {
                    survivors.push(src.span);
                }
            }
            Block::Table(t) => {
                if let Some(sp) = t.src_span {
                    survivors.push(sp);
                }
            }
        }
    }
    let contains =
        |outer: (usize, usize), inner: (usize, usize)| outer.0 <= inner.0 && inner.1 <= outer.1;
    let mut doomed: Vec<(usize, usize)> = sec
        .removed_spans
        .iter()
        .copied()
        .filter(|&t| valid(t))
        // A surviving block inside (or equal to) the tombstone → keep the bytes.
        .filter(|&t| !survivors.iter().any(|&s| contains(t, s)))
        .collect();
    doomed.sort_by_key(|&(a, b)| (a, std::cmp::Reverse(b)));
    doomed.dedup();
    // Coalesce: drop a tombstone nested in an earlier (wider) one.
    let mut outer: Vec<(usize, usize)> = Vec::new();
    for t in doomed {
        if !outer.iter().any(|&o| contains(o, t)) {
            outer.push(t);
        }
    }

    let overlaps = |x: (usize, usize), y: (usize, usize)| x.0 < y.1 && y.0 < x.1;
    let host_of = |t: (usize, usize)| {
        survivors
            .iter()
            .copied()
            .filter(|&s| s != t && contains(s, t))
            .min_by_key(|&(s0, s1)| s1 - s0)
    };
    // PASS 1 — tables inside a SURVIVING host paragraph → rewrite (or patch) the host. First, so the
    // secPr migration below (pass 2) finds a host rewrite as an ordinary edit to patch.
    for &(a, b) in &outer {
        let Some(host) = host_of((a, b)) else {
            continue;
        };
        let cut = &original[a..b];
        if let Some(e) = edits.iter_mut().find(|e| (e.0, e.1) == host) {
            if let Some(pos) = e.2.find(cut) {
                e.2.replace_range(pos..pos + cut.len(), "");
                e.2 = strip_linesegarray(&e.2);
            }
        } else if !edits.iter().any(|e| overlaps((e.0, e.1), host)) {
            let mut xml = String::with_capacity(host.1 - host.0);
            xml.push_str(&original[host.0..a]);
            xml.push_str(&original[b..host.1]);
            // A host that hosted ONLY this table (the model keeps it as a zero-line anchor) would
            // reopen as an empty line — drop it so the file lays out like the model. Any sign of
            // other content (text, another table, secPr, page break, a non-text inline) keeps it.
            let bare = sec.blocks.iter().any(|blk| match blk {
                Block::Paragraph(p) => {
                    p.source.as_ref().is_some_and(|s| s.span == host)
                        && p.is_table_anchor
                        && !p.page_break_before
                        && p.runs
                            .iter()
                            .flat_map(|r| &r.content)
                            .all(|i| matches!(i, Inline::Text(t) if t.trim().is_empty()))
                }
                Block::Table(_) => false,
            }) && !xml.contains("<hp:tbl")
                && !xml.contains("<hp:secPr");
            let pending_cut = outer.iter().any(|&o| o != (a, b) && contains(host, o));
            if bare && !pending_cut {
                edits.push((host.0, host.1, String::new()));
            } else {
                edits.push((host.0, host.1, strip_linesegarray(&xml)));
            }
        } else if !edits.iter().any(|e| overlaps((e.0, e.1), (a, b))) {
            edits.push((a, b, String::new()));
        }
    }
    // PASS 2 — whole top-level paragraphs.
    for &(a, b) in &outer {
        if host_of((a, b)).is_some() {
            continue;
        }
        // Never overlap a planned edit (defensive: survivors are excluded above, so this only trips
        // on a malformed doc).
        if edits.iter().any(|e| overlaps((e.0, e.1), (a, b))) {
            continue;
        }
        let cut = &original[a..b];
        if !cut.contains("<hp:secPr") {
            edits.push((a, b, String::new()));
            continue;
        }
        // The section's first paragraph carries `<hp:secPr>` (page setup) — it can't just vanish.
        // Hancom's own shape is "the first paragraph = a run holding secPr + ctrls, then the text
        // runs", so MOVE that run onto the next surviving paragraph (no stray empty line, and the
        // reopened block count matches the model). No usable neighbour → keep a secPr-only paragraph.
        let Some((run_open, secpr)) = secpr_run(cut) else {
            continue; // unrecognized shape → keep the bytes verbatim
        };
        let moved = format!("{run_open}{secpr}</hp:run>");
        let next = survivors
            .iter()
            .copied()
            .filter(|&s| s.0 >= b && original[s.0..].starts_with("<hp:p"))
            .min_by_key(|s| s.0);
        let mut migrated = false;
        if let Some(t) = next {
            if let Some(e) = edits.iter_mut().find(|e| (e.0, e.1) == t) {
                if let Some(open_end) = e.2.find('>') {
                    e.2.insert_str(open_end + 1, &moved);
                    migrated = true;
                }
            } else if !edits.iter().any(|e| overlaps((e.0, e.1), t)) {
                if let Some(open_end) = original[t.0..].find('>') {
                    let at = t.0 + open_end + 1;
                    edits.push((at, at, moved.clone()));
                    migrated = true;
                }
            }
        }
        let replacement = if migrated {
            String::new()
        } else {
            let open_end = cut.find('>').map(|i| i + 1).unwrap_or(0);
            format!(
                "{}{run_open}{secpr}<hp:t></hp:t></hp:run></hp:p>",
                &cut[..open_end]
            )
        };
        edits.push((a, b, replacement));
    }
}

/// The `<hp:secPr>` carrier of a section-first paragraph: the run open tag, and the
/// `<hp:secPr>…</hp:secPr>` element followed by its `<hp:ctrl>` siblings (단 설정 · 머리말/꼬리말 ·
/// 쪽 번호 제어). `None` if the shape is not recognized — the caller then keeps the paragraph verbatim
/// (never a half-cut section header).
fn secpr_run(para: &str) -> Option<(String, String)> {
    let sp = para.find("<hp:secPr")?;
    let run_start = para[..sp].rfind("<hp:run")?;
    let run_open_end = run_start + para[run_start..].find('>')? + 1;
    if run_open_end > sp || para[run_start..run_open_end].ends_with("/>") {
        return None;
    }
    let sp_end = sp + para[sp..].find("</hp:secPr>")? + "</hp:secPr>".len();
    // Following `<hp:ctrl>` siblings (depth-aware: a header ctrl nests paragraphs, not ctrls, but be safe).
    let mut end = sp_end;
    while para[end..].starts_with("<hp:ctrl") {
        let mut depth = 0usize;
        let mut i = end;
        loop {
            let open = para[i..].find("<hp:ctrl").map(|k| i + k);
            let close = para[i..].find("</hp:ctrl>").map(|k| i + k)?;
            match open {
                Some(o) if o < close => {
                    depth += 1;
                    i = o + "<hp:ctrl".len();
                }
                _ => {
                    depth = depth.checked_sub(1)?;
                    i = close + "</hp:ctrl>".len();
                    if depth == 0 {
                        break;
                    }
                }
            }
        }
        end = i;
    }
    Some((
        para[run_start..run_open_end].to_string(),
        para[sp..end].to_string(),
    ))
}

/// Where each freshly-created paragraph must be spliced into the section's ORIGINAL XML (W4.1).
///
/// The append lane can only put a block at the section end, which reorders the document for any
/// paragraph born in the MIDDLE of it (캐럿 Enter / `InsertParagraphAt`). We therefore reserve the
/// paragraph's real position with a placeholder during the splice pass and swap the emitted XML in
/// afterwards — the same "anchor to the original bytes" discipline the table lane uses (057/060),
/// but a placeholder instead of a byte range, because the emitted XML can only be built later (its
/// `id`s must not collide with the ids the table lane just spliced in).
#[derive(Default)]
struct AnchorPlan {
    /// section block index → the placeholder reserved for that block.
    marks: BTreeMap<usize, String>,
    /// (original-XML byte offset, placeholders that anchor there, in document order).
    splices: Vec<(usize, String)>,
}

/// A placeholder that can never occur in real OWPML: NUL is illegal in XML 1.0, so no document
/// content, attribute value or entity can collide with it, and it carries neither `<`/`>` (the
/// `rfind("</")` append point) nor `id="`/`paraPrIDRef="` (the `max_id`/`last_attr` probes).
fn anchor_mark(bi: usize) -> String {
    format!("\u{0}ahwp-anchor-{bi}\u{0}")
}

/// Resolve every NEW paragraph's insertion point in the original section XML (W4.1).
///
/// Anchor = the nearest PRECEDING source-backed top-level paragraph's span end, else the nearest
/// FOLLOWING one's span start. Only `<hp:p>` spans qualify: a table's `src_span` addresses the
/// `<hp:tbl>` INSIDE its wrapper paragraph, so anchoring there would bury the new paragraph in
/// `<hp:p><hp:run>` — tables are skipped and their host paragraph (the very next block, since
/// `</hp:tbl>` closes first) supplies the anchor instead.
///
/// Fresh tables (`src_span: None` — `InsertTableAt`, or such a table moved by `MoveBlock`) are
/// anchored the same way (#409); they used to fall to the section-end append. A PARSED table that
/// missed the in-place lane (stale span) keeps the legacy end-append: its stale original is still
/// sitting in the bytes, so moving the duplicate next to it would be a different bug, not a fix.
fn anchor_new_paragraphs(
    original: &str,
    sec: &Section,
    dirty: &[(usize, EmitBlock)],
    edits: &[(usize, usize, String)],
) -> AnchorPlan {
    let span_of = |bi: usize| -> Option<(usize, usize)> {
        let Some(Block::Paragraph(p)) = sec.blocks.get(bi) else {
            return None;
        };
        let (a, b) = p.source.as_ref()?.span;
        // Stale/foreign span guard — degrade to the append fallback, never a bad splice or a panic.
        (a < b
            && b <= original.len()
            && original.is_char_boundary(a)
            && original.is_char_boundary(b))
        .then_some((a, b))
    };

    // #409: a PARSED table's `src_span` sits inside its host `<hp:p>` (the model keeps the host as
    // the zero-line paragraph right after the table). A fresh block whose backward neighbour is such
    // a table must land AFTER that host — anchoring at an earlier paragraph's end would put it
    // before the table it follows in the model.
    let host_end_of_table = |bi: usize| -> Option<usize> {
        let Some(Block::Table(t)) = sec.blocks.get(bi) else {
            return None;
        };
        let (ts, te) = t.src_span?;
        // The host follows the table in the model, possibly after other fresh blocks inserted
        // between them — so search forward for the paragraph whose span CONTAINS the table's.
        (bi + 1..sec.blocks.len())
            .find_map(|k| span_of(k).filter(|&(a, b)| a <= ts && te <= b))
            .map(|(_, end)| end)
    };

    let mut plan = AnchorPlan::default();
    let mut grouped: BTreeMap<usize, String> = BTreeMap::new();
    for (bi, _) in dirty {
        // Fresh blocks only: a paragraph with no `source`, or a table with no `src_span` (#409 —
        // `InsertTableAt` / a fresh table moved by `MoveBlock`). A parsed table that missed the
        // in-place lane is NOT in `dirty`'s anchorable set: its stale original still sits in the
        // bytes, so it keeps the legacy end-append (see above).
        let fresh = match sec.blocks.get(*bi) {
            Some(Block::Paragraph(p)) => p.source.is_none(),
            Some(Block::Table(t)) => t.src_span.is_none(),
            None => false,
        };
        if !fresh {
            continue;
        }
        let at = (0..*bi)
            .rev()
            .find_map(|j| host_end_of_table(j).or_else(|| span_of(j).map(|(_, end)| end)))
            .or_else(|| {
                (*bi + 1..sec.blocks.len()).find_map(|j| span_of(j).map(|(start, _)| start))
            });
        let Some(at) = at else { continue };
        // An anchor STRICTLY inside another edit's span would be swallowed by that splice. Spans are
        // paragraph boundaries so this shouldn't happen — fall back to append rather than risk it.
        if edits.iter().any(|(s0, e0, _)| *s0 < at && at < *e0) {
            continue;
        }
        let mark = anchor_mark(*bi);
        // Blocks sharing one anchor concatenate in DOCUMENT order (`dirty` is block-ordered), so a
        // multi-paragraph insert at the same seam keeps its sequence.
        grouped.entry(at).or_default().push_str(&mark);
        plan.marks.insert(*bi, mark);
    }
    plan.splices = grouped.into_iter().collect();
    plan
}

/// The in-place lane's decision for one dirty table (issue 057).
enum TablePatch {
    /// Structure unchanged → splice only the dirty cells' `<hp:tc>` spans (max fidelity: every
    /// untouched cell + the table geometry stay byte-verbatim).
    Cells(Vec<(usize, usize, String)>),
    /// Structure changed (rows/cols/op-set widths/heights/fresh cells) → replace the whole
    /// `<hp:tbl>` span with a re-synthesized table — still anchored at the original position.
    Whole(usize, usize, String),
}

/// Build the in-place splices for every dirty table that carries an original-XML span (issue 057).
/// Returns the splice list plus the block indices handled here (the append lane skips them).
/// A table whose span is missing/stale, or which collides with a paragraph edit's span (the table
/// XML lives INSIDE its wrapper `<hp:p>`), falls back to the legacy append — never a bad splice.
/// #483 — patch the placement attributes `SetTableProps` set (`Table::props_override`) onto every
/// PARSED table of the section (top-level and nested): `<hp:tbl pageBreak repeatHeader>` and the
/// table's OWN `<hp:pos treatAsChar>` (the first `<hp:pos>` before its first `<hp:tr>`). Nothing else
/// in the table changes.
///
/// When no other edit rewrites those bytes, one splice. When an edit CONTAINS them verbatim (a wrapper
/// paragraph re-emitted open-tag-only, a parent cell kept verbatim), the same bytes are replaced
/// inside that edit. A table another lane REGENERATED (whole re-emit) no longer has its original bytes
/// there — it took the override at emission ([`table_emit_props`]). A synthesized table has no span
/// and is emitted the same way.
fn apply_table_props(original: &str, sec: &Section, edits: &mut Vec<(usize, usize, String)>) {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Table>) {
        for b in blocks {
            if let Block::Table(t) = b {
                if !t.props_override.is_empty() {
                    out.push(t);
                }
                for c in &t.cells {
                    walk(&c.blocks, out);
                }
            }
        }
    }
    let mut tables = Vec::new();
    walk(&sec.blocks, &mut tables);
    let bit = |v: bool| if v { "1" } else { "0" };
    let mut splices = Vec::new();
    for t in tables {
        let Some((s0, e0)) = t.src_span else { continue };
        if e0 > original.len()
            || s0 >= e0
            || !original.is_char_boundary(s0)
            || !original.is_char_boundary(e0)
            || !original[s0..].starts_with("<hp:tbl")
        {
            continue;
        }
        let Some(open_end) = original[s0..e0].find('>').map(|i| s0 + i + 1) else {
            continue;
        };
        let first_tr = original[open_end..e0]
            .find("<hp:tr")
            .map_or(e0, |i| open_end + i);
        let pos = original[open_end..first_tr]
            .find("<hp:pos ")
            .map(|i| open_end + i)
            .and_then(|p| original[p..first_tr].find('>').map(|i| (p, p + i + 1)));
        let o = &t.props_override;
        let mut open = original[s0..open_end].to_string();
        if let Some(pb) = o.page_break {
            open = synth::set_tag_attr(&open, "pageBreak", pb.token());
        }
        if let Some(rh) = o.repeat_header {
            open = synth::set_tag_attr(&open, "repeatHeader", bit(rh));
        }
        let (end, patched) = match pos {
            Some((p0, p1)) => {
                let mut pos_tag = original[p0..p1].to_string();
                if let Some(tac) = o.treat_as_char {
                    pos_tag = synth::set_tag_attr(&pos_tag, "treatAsChar", bit(tac));
                }
                (p1, format!("{open}{}{pos_tag}", &original[open_end..p0]))
            }
            None => (open_end, open),
        };
        let old = &original[s0..end];
        if patched == old {
            continue; // the override restates the current values
        }
        let touching: Vec<usize> = edits
            .iter()
            .enumerate()
            .filter(|(_, (a, b, _))| {
                if a == b {
                    s0 < *a && *a < end
                } else {
                    *a < end && s0 < *b
                }
            })
            .map(|(i, _)| i)
            .collect();
        if touching.is_empty() {
            splices.push((s0, end, patched));
            continue;
        }
        for i in touching {
            let (a, b, xml) = &mut edits[i];
            // Edits are element-aligned (a paragraph, a cell, a whole table), so an edit touching the
            // table's open tag + `<hp:pos>` contains them entirely. One that REGENERATED the table no
            // longer carries `old` (it took the override at emission) — nothing to do there.
            debug_assert!(
                *a <= s0 && end <= *b,
                "an edit partially overlaps a table's open tag"
            );
            if *a <= s0 && end <= *b && xml.matches(old).count() == 1 {
                *xml = xml.replacen(old, &patched, 1);
            }
        }
    }
    // Appended after the scan, so one table's splice is never taken for an edit carrying another.
    edits.extend(splices);
}

fn table_inplace_edits(
    original: &str,
    sec: &Section,
    para_edits: &[(usize, usize, String)],
    table_ref: Option<&str>,
    plan: &SynthPlan,
) -> (
    Vec<(usize, usize, String)>,
    std::collections::BTreeSet<usize>,
) {
    let mut edits = Vec::new();
    let mut handled = std::collections::BTreeSet::new();
    // Fallback refs when a cell has no original paragraph to copy from — the same
    // reuse-a-valid-existing-ref strategy as the append lane, computed on the pristine XML.
    let sec_para_ref = last_attr(original, "paraPrIDRef")
        .unwrap_or("0")
        .to_string();
    let sec_plain_ref = last_attr(original, "charPrIDRef")
        .unwrap_or("0")
        .to_string();
    // New <hp:p>/<hp:tbl> ids start above the section's current max. The append lane recomputes
    // its own max AFTER these splices land, so the two lanes can never collide.
    let mut next_id = max_id(original) + 1;

    for (bi, block) in sec.blocks.iter().enumerate() {
        let Block::Table(outer) = block else { continue };
        if !block.any_dirty() {
            continue;
        }
        let t = inplace_target(original, outer);
        let Some((s0, e0)) = t.src_span else { continue };
        // Stale/foreign span guard: the span must address a `<hp:tbl>…</hp:tbl>` in THIS XML
        // (char-boundary checks first — a stale span must degrade to append, never panic).
        if !valid_tbl_span(original, (s0, e0)) {
            continue;
        }
        // A dirty WRAPPER paragraph's re-emit span contains the table's span — splicing both
        // would corrupt the XML. Yield to the paragraph edit; the table keeps the append lane.
        if para_edits.iter().any(|(ps, pe, _)| *ps < e0 && s0 < *pe) {
            continue;
        }
        let patch = build_table_patch(
            original,
            (s0, e0),
            t,
            table_ref,
            plan,
            &sec_para_ref,
            &sec_plain_ref,
            &mut next_id,
        );
        // #645 — a reflowed table (its cell widths may have changed) loses every `<hp:linesegarray>`:
        // Hangul's stored lines were laid out at the old widths. `drop_stale_stored_lines` cleared the
        // same lines in the model, so the reopened file lays out as the edited one did.
        if hwp_model::document::table_subtree_reflowed(t) {
            let xml = match patch {
                TablePatch::Whole(_, _, xml) => xml,
                TablePatch::Cells(cell_edits) => splice_cells(original, (s0, e0), &cell_edits),
            };
            edits.push((s0, e0, strip_linesegarray(&xml)));
        } else {
            match patch {
                TablePatch::Cells(cell_edits) => edits.extend(cell_edits),
                TablePatch::Whole(a, b, xml) => edits.push((a, b, xml)),
            }
        }
        handled.insert(bi);
    }
    // #645 — an untouched table that was reflowed (a page-layout change flags every table) keeps its
    // bytes but drops its `<hp:linesegarray>`, like the edited ones above.
    for block in &sec.blocks {
        let Block::Table(t) = block else { continue };
        if block.any_dirty() || !hwp_model::document::table_subtree_reflowed(t) {
            continue;
        }
        let Some((s0, e0)) = t.src_span else { continue };
        if !valid_tbl_span(original, (s0, e0))
            || para_edits.iter().any(|(ps, pe, _)| *ps < e0 && s0 < *pe)
        {
            continue;
        }
        let stripped = strip_linesegarray(&original[s0..e0]);
        if stripped != original[s0..e0] {
            edits.push((s0, e0, stripped));
        }
    }
    (edits, handled)
}

/// The table span `original[s0..e0]` with non-overlapping cell edits (absolute offsets) applied.
fn splice_cells(
    original: &str,
    (s0, e0): (usize, usize),
    cell_edits: &[(usize, usize, String)],
) -> String {
    let mut sorted: Vec<&(usize, usize, String)> = cell_edits.iter().collect();
    sorted.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(e0 - s0);
    let mut at = s0;
    for (a, b, xml) in sorted {
        out.push_str(&original[at..*a]);
        out.push_str(xml);
        at = *b;
    }
    out.push_str(&original[at..e0]);
    out
}

/// The table whose own `<hp:tc>` spans the in-place lane patches for a dirty top-level table.
///
/// Chosen by WHERE the edit landed, never by the content-derived [`Table::frame_inner`] /
/// [`Table::edit_target`] classification — that predicate looks at the cell's text, and an edit can
/// flip it. Emptying the text beside a box cell's nested table (`SetTableCellRuns` with an empty
/// run) turns a normal 1×1 box into a "frame"; `edit_target()` then named the CLEAN inner table, the
/// lane skipped the block, and the append lane wrote the whole edited box again at the section end
/// while the stale original stayed in place (nested table duplicated, edit invisible). The reverse
/// flip (a frame's inner table shrunk to one row) dropped the edit the same way.
///
/// 1. the outer table itself was edited (structure, geometry, any own cell, or any direct paragraph
///    inside an own cell) → the outer table (never check `outer.dirty` alone: path-based inner edits
///    also mark the top-level table dirty for layout invalidation);
/// 2. else a 1×1 table whose cell holds exactly one nested table that carries the dirt AND has a
///    valid `<hp:tbl>…</hp:tbl>` span in `original` → that nested table (issue 060: only the inner
///    `<hp:tc>`s are spliced, the wrapper stays verbatim);
/// 3. else the outer table — a dirty table with a valid span is always re-emitted AT its span,
///    never appended (appending a span-carrying table is what duplicates it).
fn inplace_target<'a>(original: &str, outer: &'a Table) -> &'a Table {
    // #645 — a reflowed table is patched (and its `<hp:linesegarray>` dropped) as a whole.
    if outer.widths_reflowed() {
        return outer;
    }
    // The rule lives in the model (`Table::inplace_target`) — `drop_stale_stored_lines` reads it too.
    let target = outer.inplace_target();
    if std::ptr::eq(target, outer)
        || target
            .src_span
            .is_some_and(|sp| valid_tbl_span(original, sp))
    {
        target
    } else {
        outer
    }
}

/// Whether `span` addresses a `<hp:tbl>…</hp:tbl>` slice in `original` (char-boundary checked).
fn valid_tbl_span(original: &str, (s0, e0): (usize, usize)) -> bool {
    e0 <= original.len()
        && s0 < e0
        && original.is_char_boundary(s0)
        && original.is_char_boundary(e0)
        && original[s0..].starts_with("<hp:tbl")
        && original[..e0].ends_with("</hp:tbl>")
}

/// Decide + build the in-place patch for ONE dirty table whose original span checks out.
#[allow(clippy::too_many_arguments)]
fn build_table_patch(
    original: &str,
    (s0, e0): (usize, usize),
    t: &Table,
    table_ref: Option<&str>,
    plan: &SynthPlan,
    sec_para_ref: &str,
    sec_plain_ref: &str,
    next_id: &mut u64,
) -> TablePatch {
    let open_end = original[s0..].find('>').map(|i| s0 + i + 1).unwrap_or(e0);
    let open_tag = &original[s0..open_end];
    // Reuse the original table's own borderFill for freshly-emitted cells; fall back to the
    // doc-level table ref, then "1" (the append lane's chain).
    let bf_owned = first_attr(open_tag, "borderFillIDRef")
        .map(str::to_string)
        .or_else(|| table_ref.map(str::to_string))
        .unwrap_or_else(|| "1".to_string());
    let bf = bf_owned.as_str();

    // STRUCTURE CHECK — per-cell surgery is only sound when the table's shape is untouched:
    // row/col counts still match the original XML, no op EDITED the widths/heights (issue #196 Batch
    // C: the parser now fills geometry from the original `<hp:cellSz>`, so we gate on the explicit
    // `geometry_edited` flag instead of "widths/heights empty"), at least one dirty cell, and every
    // dirty cell still addressable by its original `<hp:tc>` span inside this table.
    let same_rows =
        first_attr(open_tag, "rowCnt").and_then(|v| v.trim().parse::<usize>().ok()) == Some(t.rows);
    let same_cols =
        first_attr(open_tag, "colCnt").and_then(|v| v.trim().parse::<usize>().ok()) == Some(t.cols);
    let geometry_untouched = !t.geometry_edited;
    let dirty_cells: Vec<&Cell> = t.cells.iter().filter(|c| c.any_dirty()).collect();
    let cell_spans_ok = !dirty_cells.is_empty()
        && dirty_cells.iter().all(|c| {
            c.src_span.is_some_and(|(cs, ce)| {
                cs >= open_end
                    && ce <= e0
                    && cs < ce
                    && original.is_char_boundary(cs)
                    && original.is_char_boundary(ce)
                    && original[cs..].starts_with("<hp:tc")
            })
        });

    // #442 — rows deleted / columns inserted or deleted: the cells' grid addresses changed, so the
    // per-cell patch below would leave stale `cellAddr`s. Rebuild the rows from each cell's ORIGINAL
    // `<hp:tc>` (body verbatim, addresses re-written) — the whole-table re-emit is the fallback only.
    // #690 — a width/height edit takes the same road: only the size attributes change, so a cell keeps
    // everything else it holds. The stored line layout goes with it (`drop_stale_stored_lines` clears the
    // model's copy for a table whose geometry was edited).
    if t.structure_edited || t.geometry_edited {
        if let Some(xml) = structural_table_xml(
            original,
            (s0, e0),
            open_end,
            t,
            table_ref,
            plan,
            bf,
            sec_para_ref,
            sec_plain_ref,
            next_id,
        ) {
            let xml = if t.rewrites_whole() {
                strip_linesegarray(&xml)
            } else {
                xml
            };
            return TablePatch::Whole(s0, e0, xml);
        }
    }
    if same_rows && same_cols && geometry_untouched && cell_spans_ok {
        let mut cell_edits = Vec::new();
        let mut ok = true;
        for cell in &dirty_cells {
            let (cs, ce) = cell.src_span.expect("checked by cell_spans_ok");
            // #479 — when this cell itself was not edited and only nested table(s) inside it are
            // dirty, patch those nested tables surgically in place: keeps this cell's own tags,
            // sibling paragraphs, stored lines, and untouched nested cells byte-verbatim, and
            // coexists with edits to any sibling outer cell.
            if !cell.own_dirty() {
                if let Some(nested) = patch_nested_tables_in_cell(
                    original,
                    (cs, ce),
                    cell,
                    table_ref,
                    plan,
                    sec_para_ref,
                    sec_plain_ref,
                    next_id,
                ) {
                    cell_edits.extend(nested);
                    continue;
                }
            }
            match patch_cell_xml(
                original,
                (cs, ce),
                cell,
                table_ref,
                plan,
                bf,
                sec_para_ref,
                sec_plain_ref,
                next_id,
                cell.dirty.is_dirty(),
            ) {
                Some(xml) => cell_edits.push((cs, ce, xml)),
                None => {
                    ok = false; // malformed segment → don't half-patch; re-emit the whole table
                    break;
                }
            }
        }
        if ok {
            return TablePatch::Cells(cell_edits);
        }
    }

    // WHOLE-TABLE re-emit at the original anchor. The table stays inside its original wrapper
    // `<hp:p><hp:run>` (only the `<hp:tbl>` span is replaced), so document order is preserved.
    let cref = |idx: usize| {
        plan.char_id(idx)
            .unwrap_or_else(|| sec_plain_ref.to_string())
    };
    let pref = |idx: usize| {
        plan.para_id(idx)
            .unwrap_or_else(|| sec_para_ref.to_string())
    };
    let ctx = BodyCtx {
        cref: &cref,
        pref: &pref,
        base_para_ref: sec_para_ref,
        plain_ref: sec_plain_ref,
        bf,
        bf_ref: &plan.bf_ref,
        wide_blank_is_element: plan.wide_blank_is_element,
    };
    // Same projection as project_block's Table arm (054) — kept inline because the in-place lane
    // re-emits from a &Table, not a &Block.
    let et = EmitTable {
        rows: t.rows.max(1),
        cols: t.cols.max(1),
        cells: placed_cells(t),
        col_widths: t.col_widths.clone(),
        row_heights: t.row_heights.clone(),
        padding: t.padding,
        outer_margin: emit_outer_margin(t),
        bf_key: bf_spec(&t.borders, None, None).map(|s| bf_key(&s)),
        page_break: false, // in-place re-emit stays inside the original wrapper <hp:p>
        fixed_row_heights: t.fixed_row_heights,
        header_off: table_emit_props(t).1,
        title_cells_known: t.title_cells_known,
        holder_char: None,
        holder_marks: String::new(),
        holder_para: None, // in-place re-emit stays inside the original holder <hp:p>
        treat_as_char: table_emit_props(t).0,
        float: t.float_placement.clone(),
        tbl_page_break: table_emit_props(t).2,
        caption: t.caption.as_ref().map(EmitCaption::of),
    };
    let tid = *next_id;
    *next_id += 1;
    let mut xml = String::new();
    emit_table(&mut xml, tid, &et, &ctx, next_id);
    TablePatch::Whole(s0, e0, xml)
}

/// The byte range of a cell's OWN `<hp:{name} …/>` element inside its `<hp:tc>` XML — searched
/// OUTSIDE the cell's `<hp:subList>` (a nested table's cells carry their own `cellAddr`/…).
fn own_cell_elem(tc: &str, name: &str) -> Option<(usize, usize)> {
    let pat = format!("<hp:{name} ");
    let sub_open = tc.find("<hp:subList");
    let sub_close = tc.rfind("</hp:subList>").map(|i| i + "</hp:subList>".len());
    let after = sub_close.unwrap_or(0);
    let at = tc[after..].find(&pat).map(|i| after + i).or_else(|| {
        let before = sub_open.unwrap_or(tc.len());
        tc[..before].find(&pat)
    })?;
    let end = at + tc[at..].find('>')? + 1;
    Some((at, end))
}

/// Set attributes on a cell's own `<hp:{name}>` element (see [`own_cell_elem`]). `None` when absent.
fn set_cell_elem_attrs(tc: &str, name: &str, attrs: &[(&str, String)]) -> Option<String> {
    let (a, b) = own_cell_elem(tc, name)?;
    let mut el = tc[a..b].to_string();
    for (k, v) in attrs {
        el = synth::set_attr(&el, k, v);
    }
    Some(format!("{}{el}{}", &tc[..a], &tc[b..]))
}

/// A cell's ORIGINAL `<hp:tc>` slice when its span is valid inside this table's XML.
fn valid_cell_span(original: &str, open_end: usize, e0: usize, c: &Cell) -> Option<(usize, usize)> {
    c.src_span.filter(|&(cs, ce)| {
        cs >= open_end
            && ce <= e0
            && cs < ce
            && original.is_char_boundary(cs)
            && original.is_char_boundary(ce)
            && original[cs..].starts_with("<hp:tc")
    })
}

/// #543 — where a table's OWN rows start in its body XML (the text after `<hp:tbl …>`): the first
/// `<hp:tr` past the table's caption. A caption may hold a table with rows of its own, and taking ITS
/// `<hp:tr` cut the copied head mid-caption — the saved section no longer parsed (review of #578).
fn first_row_offset(body: &str) -> Option<usize> {
    const OPEN: &str = "<hp:caption";
    const CLOSE: &str = "</hp:caption>";
    let tr = body.find("<hp:tr")?;
    let mut from = 0;
    if let Some(start) = body[..tr].find(OPEN) {
        let (mut depth, mut i) = (0usize, start);
        loop {
            let close = i + body[i..].find(CLOSE)?;
            match body[i..].find(OPEN).map(|k| i + k) {
                Some(open) if open < close => {
                    depth += 1;
                    i = open + OPEN.len();
                }
                _ => {
                    depth = depth.saturating_sub(1);
                    i = close + CLOSE.len();
                    if depth == 0 {
                        from = i;
                        break;
                    }
                }
            }
        }
    }
    body[from..].find("<hp:tr").map(|k| from + k)
}

/// #479 — surgically patch every dirty nested `<hp:tbl>` inside a clean host cell (`!cell.own_dirty()`).
/// Each dirty nested table must carry a valid `<hp:tbl>…</hp:tbl>` span inside `(cs, ce)` and is
/// delegated to [`build_table_patch`], keeping the host cell's `<hp:tc>` tags, sibling paragraphs,
/// stored lines, and untouched nested cells byte-verbatim. Returns `None` when no nested table is
/// dirty or any dirty nested table lacks a valid span inside the cell (caller falls back to
/// `patch_cell_xml`).
#[allow(clippy::too_many_arguments)]
fn patch_nested_tables_in_cell(
    original: &str,
    (cs, ce): (usize, usize),
    cell: &Cell,
    table_ref: Option<&str>,
    plan: &SynthPlan,
    sec_para_ref: &str,
    sec_plain_ref: &str,
    next_id: &mut u64,
) -> Option<Vec<(usize, usize, String)>> {
    let mut dirty_nested = Vec::new();
    for b in &cell.blocks {
        if let Block::Table(nt) = b {
            if b.any_dirty() {
                let (ns, ne) = nt.src_span?;
                if ns < cs || ne > ce || !valid_tbl_span(original, (ns, ne)) {
                    return None;
                }
                dirty_nested.push((nt, (ns, ne)));
            }
        }
    }
    if dirty_nested.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for (nt, span) in dirty_nested {
        match build_table_patch(
            original,
            span,
            nt,
            table_ref,
            plan,
            sec_para_ref,
            sec_plain_ref,
            next_id,
        ) {
            TablePatch::Cells(edits) => out.extend(edits),
            TablePatch::Whole(a, b, xml) => out.push((a, b, xml)),
        }
    }
    Some(out)
}

/// #442 — re-emit a table whose ROW/COLUMN STRUCTURE an op changed (`Table::structure_edited`) from
/// its ORIGINAL XML: the `<hp:tbl>` open tag (rowCnt/colCnt patched), every table-level child before
/// its own first `<hp:tr>` ([`first_row_offset`] — sz height/width patched, pos/margins/caption verbatim), then fresh `<hp:tr>`
/// rows whose `<hp:tc>`s are each cell's original XML (body byte-verbatim unless its content was
/// edited) with `cellAddr`/`cellSpan`/`cellSz` re-written. A NEW cell copies a template `<hp:tc>`
/// (look + fallback shape refs), body rebuilt from its own content and `name` cleared: a cloned row's
/// cell (#457 row append/insert) its `Cell::template_span` — the template row's cell, height and
/// borders included — else (an inserted column) the nearest same-row cell. Heights: a cell whose rows
/// changed writes its ORIGINAL height ± `Cell::height_delta`, the table's `<hp:sz height>` its
/// original ± `Table::height_delta` (#457 — re-summing derived floors moved untouched heights).
/// `None` (→ whole-table re-emit) when the XML doesn't match expectations.
#[allow(clippy::too_many_arguments)]
fn structural_table_xml(
    original: &str,
    (s0, e0): (usize, usize),
    open_end: usize,
    t: &Table,
    table_ref: Option<&str>,
    plan: &SynthPlan,
    bf: &str,
    sec_para_ref: &str,
    sec_plain_ref: &str,
    next_id: &mut u64,
) -> Option<String> {
    let close = e0.checked_sub("</hp:tbl>".len())?;
    let body = original.get(open_end..close)?;
    let first_tr = first_row_offset(body)?;
    let last_tr = body.rfind("</hp:tr>")? + "</hp:tr>".len();
    let (prefix, tail) = (&body[..first_tr], &body[last_tr..]);
    let (rows, cols) = (t.rows.max(1), t.cols.max(1));

    // Per-row heights: the heights an op set, else the fixed floors, else the stored auto-fit floors (the
    // parser keeps one per row).
    let heights_set = t.row_heights_edited && t.row_heights.len() == rows;
    let rh: Option<&[HwpUnit]> =
        if heights_set || (t.fixed_row_heights && t.row_heights.len() == rows) {
            Some(&t.row_heights)
        } else if t.stored_row_heights.len() == rows {
            Some(&t.stored_row_heights)
        } else if t.row_heights.len() == rows {
            Some(&t.row_heights)
        } else {
            None
        };
    let span_h = |r: usize, n: usize| -> Option<i64> {
        rh.map(|h| {
            h[r.min(rows)..(r + n.max(1)).min(rows)]
                .iter()
                .map(|&x| i64::from(x.max(0)))
                .sum()
        })
    };
    let widths_ok = t.col_widths.len() == cols && t.col_widths.iter().all(|&w| w > 0);
    let span_w = |c: usize, n: usize| -> i64 {
        t.col_widths[c.min(cols)..(c + n.max(1)).min(cols)]
            .iter()
            .map(|&w| i64::from(w))
            .sum()
    };

    let mut open = synth::set_attr(&original[s0..open_end], "rowCnt", &rows.to_string());
    open = synth::set_attr(&open, "colCnt", &cols.to_string());
    let mut head = prefix.to_string();
    if let Some(i) = head.find("<hp:sz ") {
        let j = i + head[i..].find('>')? + 1;
        let mut el = head[i..j].to_string();
        // #457 — ORIGINAL height + the rows the ops added/removed. Re-summing the derived per-row
        // floors would rewrite the height of a table whose stored `height` differs from that sum.
        if let Some(h) = span_h(0, rows).filter(|_| heights_set) {
            el = synth::set_attr(&el, "height", &h.to_string());
        } else if t.height_delta != 0 {
            if let Some(h) = first_attr(&el, "height").and_then(|v| v.trim().parse::<i64>().ok()) {
                el = synth::set_attr(&el, "height", &(h + t.height_delta).max(0).to_string());
            }
        }
        if widths_ok {
            el = synth::set_attr(&el, "width", &span_w(0, cols).to_string());
        }
        head = format!("{}{el}{}", &head[..i], &head[j..]);
    }

    let spanned: Vec<(&Cell, (usize, usize))> = t
        .cells
        .iter()
        .filter(|c| c.active)
        .filter_map(|c| valid_cell_span(original, open_end, e0, c).map(|sp| (c, sp)))
        .collect();
    let mut out = String::with_capacity(e0 - s0 + 256);
    out.push_str(&open);
    out.push_str(&head);
    for r in 0..rows {
        let mut row_cells: Vec<&Cell> = t
            .cells
            .iter()
            .filter(|c| c.active && c.row == r && c.col < cols)
            .collect();
        if row_cells.is_empty() {
            continue; // fully covered by row-spans from above (same rule as emit_table)
        }
        row_cells.sort_by_key(|c| c.col);
        out.push_str("<hp:tr>");
        for cell in row_cells {
            let own = valid_cell_span(original, open_end, e0, cell);
            let in_table = |sp: (usize, usize)| {
                let (cs, ce) = sp;
                cs >= open_end
                    && ce <= e0
                    && cs < ce
                    && original.is_char_boundary(cs)
                    && original.is_char_boundary(ce)
                    && original[cs..].starts_with("<hp:tc")
            };
            let (cs, ce) = match own {
                Some(sp) => sp,
                // #457 — a cloned row's cell copies the template row's cell it was made from.
                None => match cell.template_span.filter(|&sp| in_table(sp)) {
                    Some(sp) => sp,
                    // Else (#442 inserted column): the nearest same-row cell, else the nearest row's.
                    None => spanned
                        .iter()
                        .min_by_key(|(c, _)| (c.row.abs_diff(r), c.col.abs_diff(cell.col)))
                        .map(|(_, sp)| *sp)?,
                },
            };
            // #457 — only an op-edited cell is rebuilt: a cell the row/column op merely MOVED (or a
            // merge it extended) keeps its `<hp:tc>` byte-verbatim. Running it through the patch would
            // re-point a parsed shade at a synthesized fill (the parser fills `shade_color` from the
            // original borderFill) and lose what that fill alone carries (dotted edges, ids).
            let mut tc = if own.is_some() && !cell.any_dirty() {
                original[cs..ce].to_string()
            } else if own.is_some() && !cell.own_dirty() {
                match patch_nested_tables_in_cell(
                    original,
                    (cs, ce),
                    cell,
                    table_ref,
                    plan,
                    sec_para_ref,
                    sec_plain_ref,
                    next_id,
                ) {
                    Some(nested) => splice_cells(original, (cs, ce), &nested),
                    None => patch_cell_xml(
                        original,
                        (cs, ce),
                        cell,
                        table_ref,
                        plan,
                        bf,
                        sec_para_ref,
                        sec_plain_ref,
                        next_id,
                        false,
                    )?,
                }
            } else {
                // A cloned row's cell keeps its template's fill unless an op changed the shade.
                // An own cell rebuilt only for dirty nested content (cell.dirty == false) also
                // keeps its original borderFill verbatim (parsed shade_color must not re-point).
                let repoint = (own.is_some() && cell.dirty.is_dirty())
                    || (own.is_none()
                        && (cell.template_span.is_none()
                            || t.cells
                                .iter()
                                .find(|c| c.src_span == cell.template_span)
                                .is_none_or(|tpl| tpl.shade_color != cell.shade_color)));
                patch_cell_xml(
                    original,
                    (cs, ce),
                    cell,
                    table_ref,
                    plan,
                    bf,
                    sec_para_ref,
                    sec_plain_ref,
                    next_id,
                    repoint,
                )?
            };
            if own.is_none() {
                let tc_open_end = tc.find('>')? + 1;
                let opened = synth::set_attr(&tc[..tc_open_end], "name", "");
                tc = format!("{opened}{}", &tc[tc_open_end..]);
            }
            let (row_span, col_span) = (cell.row_span.max(1), cell.col_span.max(1));
            tc = set_cell_elem_attrs(
                &tc,
                "cellAddr",
                &[
                    ("colAddr", cell.col.to_string()),
                    ("rowAddr", r.to_string()),
                ],
            )?;
            // The original span (before the op) decides whether the stored height is still right.
            let orig_row_span = own_cell_elem(&tc, "cellSpan")
                .and_then(|(a, b)| first_attr(&tc[a..b], "rowSpan"))
                .and_then(|v| v.trim().parse::<usize>().ok());
            let orig_h = own_cell_elem(&tc, "cellSz")
                .and_then(|(a, b)| first_attr(&tc[a..b], "height"))
                .and_then(|v| v.trim().parse::<i64>().ok());
            tc = set_cell_elem_attrs(
                &tc,
                "cellSpan",
                &[
                    ("colSpan", col_span.to_string()),
                    ("rowSpan", row_span.to_string()),
                ],
            )?;
            let mut sz: Vec<(&str, String)> = Vec::new();
            // After a geometry edit a cell's own stored width is stale — the column grid decides, as in
            // `placed_cells` and the typesetter (`place::cell_boxes`).
            let own_width = cell.width.filter(|&w| w > 0 && !t.geometry_edited);
            if let Some(w) = own_width {
                sz.push(("width", w.to_string()));
            } else if widths_ok {
                sz.push(("width", span_w(cell.col, col_span).to_string()));
            }
            // #457 — a cell whose rows changed keeps its ORIGINAL height ± the rows added/removed
            // (`Cell::height_delta`); a fresh cell spanning as many rows as its template keeps the
            // template's height. Only without either does the derived per-row sum decide.
            let keeps_shape = orig_row_span == Some(row_span);
            if heights_set {
                if let Some(h) = span_h(r, row_span) {
                    sz.push(("height", h.to_string()));
                }
            } else if cell.height_delta != 0 && orig_h.is_some() {
                let h = orig_h.unwrap_or(0) + cell.height_delta;
                sz.push(("height", h.max(0).to_string()));
            } else if !keeps_shape {
                if let Some(h) = span_h(r, row_span) {
                    sz.push(("height", h.to_string()));
                }
            }
            if !sz.is_empty() {
                tc = set_cell_elem_attrs(&tc, "cellSz", &sz).unwrap_or(tc);
            }
            out.push_str(&tc);
        }
        out.push_str("</hp:tr>");
    }
    out.push_str(tail);
    out.push_str("</hp:tbl>");
    Some(out)
}

/// Surgically re-emit ONE dirty cell: the `<hp:tc …>` open tag, the `<hp:subList …>` open tag and
/// everything AFTER `</hp:subList>` (cellAddr/cellSpan/cellSz/cellMargin) stay byte-verbatim; only
/// the subList CHILDREN (the cell's paragraphs/nested tables) are rebuilt from the edited AST —
/// and ONLY when the content itself was edited ([`cell_content_dirty`]); a cell-level-only edit
/// (shade) keeps its whole body byte-verbatim and patches just the open tag's `borderFillIDRef`.
/// Falls back to the cell's own original paraPr/charPr refs so a centered/styled cell keeps its
/// look. Returns None when the segment doesn't parse as `<hp:tc>…<hp:subList>…</hp:subList>…` —
/// the caller then re-emits the whole table instead (never a half-patch). `repoint_shade` = false keeps the
/// `<hp:tc>` fill as is (#457 — a cloned row's cell keeps its template's fill).
#[allow(clippy::too_many_arguments)]
fn patch_cell_xml(
    original: &str,
    (cell_at, cell_end): (usize, usize),
    cell: &Cell,
    table_ref: Option<&str>,
    plan: &SynthPlan,
    bf: &str,
    sec_para_ref: &str,
    sec_plain_ref: &str,
    next_id: &mut u64,
    repoint_shade: bool,
) -> Option<String> {
    let cell_orig = original.get(cell_at..cell_end)?;
    if !cell_orig.starts_with("<hp:tc") {
        return None;
    }
    let sub = cell_orig.find("<hp:subList")?;
    let open_end = sub + cell_orig[sub..].find('>')? + 1;
    // The LAST close is the cell's own subList (a nested table's subLists all close earlier).
    let close = cell_orig.rfind("</hp:subList>")?;
    if close < open_end {
        return None;
    }

    let mut out;
    if cell.content_dirty() {
        // Content edit (SetTableCellRuns): rebuild the subList children from the edited AST.
        // Cell-local fallback refs: keep the cell's original paragraph/char refs when present (a
        // centered gov-doc cell stays centered), else the section-level fallback.
        let inner = &cell_orig[open_end..close];
        let para_ref = last_attr(inner, "paraPrIDRef")
            .unwrap_or(sec_para_ref)
            .to_string();
        let plain_ref = last_attr(inner, "charPrIDRef")
            .unwrap_or(sec_plain_ref)
            .to_string();
        let cref = |idx: usize| plan.char_id(idx).unwrap_or_else(|| plain_ref.clone());
        let pref = |idx: usize| plan.para_id(idx).unwrap_or_else(|| para_ref.clone());
        let ctx = BodyCtx {
            cref: &cref,
            pref: &pref,
            base_para_ref: &para_ref,
            plain_ref: &plain_ref,
            bf,
            bf_ref: &plan.bf_ref,
            wide_blank_is_element: plan.wide_blank_is_element,
        };
        // An UNTOUCHED nested table inside this cell's own original bytes rides byte-verbatim (round-
        // trip moat): re-synthesizing it from the AST would re-point its borderFills and drop what
        // the model does not carry. Only for the cell's OWN span — a cloned row's cell (#457) points at
        // its template's bytes, and copying those would duplicate element ids.
        let own_span = cell.src_span == Some((cell_at, cell_at + cell_orig.len()));
        let verbatim = |b: &Block| -> Option<(String, String)> {
            let Block::Table(nt) = b else { return None };
            if !own_span || b.any_dirty() {
                return None;
            }
            verbatim_nested_table(cell_orig, cell_at, open_end, close, nt)
        };
        // #690 — the cell's own paragraphs that still have their place in these bytes: each is written back
        // from them (text rewritten when edited, every element copied), together with what sits INSIDE its
        // elements — a nested table, a text box's paragraphs — which the parser lists as blocks of their own.
        let hosts: Vec<(&Paragraph, &CellParaSource)> = cell
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) if own_span => p.cell_source.as_ref().map(|s| (p, s)),
                _ => None,
            })
            .filter(|(_, s)| {
                !s.nested && valid_cell_para(original, (cell_at + open_end, cell_at + close), s)
            })
            .collect();
        let hosted = |b: &Block| {
            let span = match b {
                Block::Paragraph(p) => p.cell_source.as_ref().map(|s| s.span),
                Block::Table(t) => t.src_span,
            };
            span.is_some_and(|x| hosts.iter().any(|(_, h)| h.span.0 < x.0 && x.1 < h.span.1))
        };
        let mut body = String::new();
        let mut pending: Vec<EmitBlock> = Vec::new();
        for b in &cell.blocks {
            if hosted(b) {
                continue;
            }
            // The empty holder of a new table: the table's own wrapper is written for it (`emit_blocks`).
            if matches!(b, Block::Paragraph(p) if p.cell_source.is_none() && is_pure_table_anchor(p))
            {
                continue;
            }
            if let Block::Paragraph(p) = b {
                if let Some((_, src)) = hosts.iter().find(|(h, _)| std::ptr::eq(*h, p)) {
                    if !pending.is_empty() {
                        emit_cell_content(&mut body, &pending, &ctx, next_id);
                        pending.clear();
                    }
                    let nested = nested_table_edits(
                        original,
                        src,
                        &cell.blocks,
                        table_ref,
                        plan,
                        sec_para_ref,
                        sec_plain_ref,
                        next_id,
                    );
                    body.push_str(&rewrite_cell_paragraph(original, p, src, &nested, &ctx));
                    continue;
                }
            }
            match verbatim(b) {
                Some((holder, tbl)) => {
                    if !pending.is_empty() {
                        emit_cell_content(&mut body, &pending, &ctx, next_id);
                        pending.clear();
                    }
                    body.push_str(&holder);
                    body.push_str(&tbl);
                    body.push_str("<hp:t></hp:t></hp:run></hp:p>");
                }
                None => pending.push(project_block(b)),
            }
        }
        if !pending.is_empty() || body.is_empty() {
            emit_cell_content(&mut body, &pending, &ctx, next_id);
        }

        out = String::with_capacity(cell_orig.len() + body.len());
        out.push_str(&cell_orig[..open_end]);
        out.push_str(&body);
        out.push_str(&cell_orig[close..]);
    } else {
        // Cell-level-only edit (shade): the body — including any un-modeled pic/equation/ctrl the
        // parse AST can't represent — stays byte-verbatim ("사용자 콘텐츠 삭제 금지").
        out = cell_orig.to_string();
    }

    // Shade edit (SetTableCellShade): re-point the verbatim tc open tag's borderFillIDRef at the
    // synthesized shaded fill. `shade_color` is only ever Some when an op set it (the parser
    // leaves it None), so untouched cells keep their original fill byte-verbatim.
    // (Post-054 the shade-only map is gone: the canonical borderFill key covers edges+shade. The
    // shade_color gate is load-bearing — only op-set shades may re-point a verbatim cell's fill.)
    if let Some(id) = cell
        .shade_color
        .filter(|_| repoint_shade)
        .and_then(|_| cell_bf_spec(cell))
        .map(|s| bf_key(&s))
        .and_then(|k| plan.bf_ref.get(&k))
    {
        let tc_open_end = out.find('>')? + 1;
        let patched = synth::set_attr(&out[..tc_open_end], "borderFillIDRef", id);
        out = format!("{patched}{}", &out[tc_open_end..]);
    }
    Some(out)
}

/// Whether a cell paragraph's recorded place still addresses a `<hp:p>` inside `[lo, hi)` of the section XML,
/// with its elements in order inside it. A stale place falls back to rebuilding from the model.
fn valid_cell_para(original: &str, (lo, hi): (usize, usize), src: &CellParaSource) -> bool {
    let (a, b) = src.span;
    let Some(xml) = original.get(a..b).filter(|_| lo <= a && b <= hi) else {
        return false;
    };
    let mut from = a + 1; // elements may touch each other, not the open tag
    xml.starts_with("<hp:p")
        && xml.ends_with("</hp:p>")
        && src.elements.iter().all(|e| {
            let ok = from <= e.span.0
                && e.span.0 < e.span.1
                && original.get(e.span.0..e.span.1).is_some();
            from = e.span.1;
            ok && from < b
        })
}

/// #690 — the edits to make inside a cell paragraph's elements: every nested table it hosts that was
/// edited (patched in place, like [`patch_nested_tables_in_cell`]) or deleted (cut).
#[allow(clippy::too_many_arguments)]
fn nested_table_edits(
    original: &str,
    src: &CellParaSource,
    blocks: &[Block],
    table_ref: Option<&str>,
    plan: &SynthPlan,
    sec_para_ref: &str,
    sec_plain_ref: &str,
    next_id: &mut u64,
) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut kept = Vec::new();
    for b in blocks {
        let Block::Table(t) = b else { continue };
        let Some(span) = t.src_span.filter(|x| src.span.0 < x.0 && x.1 < src.span.1) else {
            continue;
        };
        kept.push(span);
        if !b.any_dirty() || !valid_tbl_span(original, span) {
            continue;
        }
        match build_table_patch(
            original,
            span,
            t,
            table_ref,
            plan,
            sec_para_ref,
            sec_plain_ref,
            next_id,
        ) {
            TablePatch::Cells(edits) => out.extend(edits),
            TablePatch::Whole(a, z, xml) => out.push((a, z, xml)),
        }
    }
    out.extend(
        src.elements
            .iter()
            .filter(|e| e.role == CellElementRole::Table && !kept.contains(&e.span))
            .map(|e| (e.span.0, e.span.1, String::new())),
    );
    out
}

/// #690 — a cell paragraph written back from its original bytes. The open tag stays (its `paraPrIDRef`
/// follows the model); an untouched body is copied; an edited one gets its text from the model with every
/// element copied at its character position. `nested` = edits inside the elements. The layout cache
/// (`<hp:linesegarray>`) goes, as for every paragraph of an edited cell — but an untouched nested table
/// keeps its own (`drop_stale_stored_lines` follows the same rule).
fn rewrite_cell_paragraph(
    original: &str,
    p: &Paragraph,
    src: &CellParaSource,
    nested: &[(usize, usize, String)],
    ctx: &BodyCtx,
) -> String {
    let (a, b) = src.span;
    let element = |e: &CellElement| {
        let edits: Vec<_> = nested
            .iter()
            .filter(|(x, y, _)| e.span.0 <= *x && *y <= e.span.1)
            .cloned()
            .collect();
        let xml = splice_cells(original, e.span, &edits);
        match e.role {
            CellElementRole::Table => xml,
            _ => strip_linesegarray(&xml),
        }
    };
    if !p.dirty.is_dirty() {
        let mut out = String::with_capacity(b - a);
        let mut at = a;
        for e in &src.elements {
            out.push_str(&strip_linesegarray(&original[at..e.span.0]));
            out.push_str(&element(e));
            at = e.span.1;
        }
        out.push_str(&strip_linesegarray(&original[at..b]));
        return out;
    }
    let open_end = original[a..b].find('>').map_or(b, |i| a + i + 1);
    let open = synth::set_attr(
        &original[a..open_end],
        "paraPrIDRef",
        &(ctx.pref)(p.para_shape),
    );
    let body = &original[open_end..b];
    let among = Among {
        elements: &src.elements,
        at: open_end,
        wide_blank_is_element: ctx.wide_blank_is_element,
    };
    write_text_among(open, body, p, among, &element, ctx.cref)
}

/// The elements a paragraph's text is written around ([`write_text_among`]).
struct Among<'a> {
    elements: &'a [CellElement],
    /// Where the paragraph's body starts in the buffer the elements' spans address.
    at: usize,
    wide_blank_is_element: bool,
}

/// `<hp:p …>` (`out`) followed by the model's text of `p` with every element at its character position, and closed.
/// `body` = the original bytes after the open tag, `xml_of` = what is written for an element, `cref` = a char shape's id.
fn write_text_among(
    mut out: String,
    body: &str,
    p: &Paragraph,
    among: Among,
    xml_of: &dyn Fn(&CellElement) -> String,
    cref: &dyn Fn(usize) -> String,
) -> String {
    let mut elements = among.elements.iter().peekable();
    let push_element = |out: &mut String, e: &CellElement| {
        let xml = xml_of(e);
        if xml.is_empty() {
            return; // a deleted nested table
        }
        // The run around it follows the model's (a format edit covers the element's own run too).
        let run = p
            .runs
            .iter()
            .find(|r| r.char_ref == e.char_ref)
            .map(|r| cref(r.char_shape))
            .or_else(|| e.char_ref.clone())
            .unwrap_or_else(|| "0".into());
        match e.place {
            CellElementPlace::Paragraph => out.push_str(&xml),
            CellElementPlace::Run => {
                out.push_str(&format!("<hp:run charPrIDRef=\"{run}\">{xml}</hp:run>"))
            }
            CellElementPlace::Text => out.push_str(&format!(
                "<hp:run charPrIDRef=\"{run}\"><hp:t>{xml}</hp:t></hp:run>"
            )),
        }
    };
    // The original text is what lies between the elements.
    let mut pieces = Vec::with_capacity(among.elements.len() + 1);
    let mut at = 0;
    let own = among.at..among.at + body.len();
    for e in among.elements.iter().filter(|e| own.contains(&e.span.0)) {
        pieces.push(&body[at..e.span.0 - among.at]);
        at = e.span.1 - among.at;
    }
    pieces.push(&body[at..]);
    let text: String = p.runs.iter().map(run_text).collect();
    let mut writer = TextWriter::following(&pieces, &text, among.wide_blank_is_element);
    let body_at = out.len();
    let mut pos = 0usize;
    for run in &p.runs {
        let text = run_text(run);
        // Beside elements an empty run is only the element's own; without any it is the blank line itself.
        if text.is_empty() && !among.elements.is_empty() {
            continue;
        }
        let cref = cref(run.char_shape);
        let mut rest = text.as_str();
        loop {
            while let Some(e) = elements.next_if(|e| e.at <= pos) {
                push_element(&mut out, e);
            }
            let cut = elements
                .peek()
                .and_then(|e| rest.char_indices().nth(e.at - pos))
                .map_or(rest.len(), |(i, _)| i);
            let (head, tail) = rest.split_at(cut);
            out.push_str(&format!(
                "<hp:run charPrIDRef=\"{cref}\"><hp:t>{}</hp:t></hp:run>",
                writer.xml(head)
            ));
            pos += head.chars().count();
            rest = tail;
            if rest.is_empty() {
                break;
            }
        }
    }
    for e in elements {
        push_element(&mut out, e);
    }
    if out.len() == body_at {
        let cref = cref(p.runs.first().map_or(0, |r| r.char_shape));
        out.push_str(&format!(
            "<hp:run charPrIDRef=\"{cref}\"><hp:t></hp:t></hp:run>"
        ));
    }
    out.push_str("</hp:p>");
    out
}

/// The original bytes of an untouched nested table inside a cell being rebuilt: `(holder, tbl)` —
/// `holder` is the open `<hp:p …><hp:run …>` pair that carried the table (byte-verbatim; the caller
/// closes it), `tbl` is the whole `<hp:tbl>…</hp:tbl>`. `None` when the table's span is not a
/// `<hp:tbl>` inside the cell's subList (`[open_end, close)`, cell-relative) or no open holder
/// `<hp:p>`/`<hp:run>` sits right before it — the caller then re-emits the table from the AST.
fn verbatim_nested_table(
    cell_orig: &str,
    cell_at: usize,
    open_end: usize,
    close: usize,
    nt: &Table,
) -> Option<(String, String)> {
    let (a, z) = nt.src_span?;
    let (a, z) = (a.checked_sub(cell_at)?, z.checked_sub(cell_at)?);
    if a < open_end || z > close || a >= z {
        return None;
    }
    let tbl = cell_orig.get(a..z)?;
    if !tbl.starts_with("<hp:tbl") || !tbl.ends_with("</hp:tbl>") {
        return None;
    }
    let before = cell_orig.get(open_end..a)?;
    let p_open = before.rfind("<hp:p ")?;
    let run_open = before.rfind("<hp:run")?;
    if run_open < p_open
        || before[p_open..].contains("</hp:p>")
        || before[run_open..].contains("</hp:run>")
    {
        return None;
    }
    let p_end = p_open + before[p_open..].find('>')? + 1;
    let run_end = run_open + before[run_open..].find('>')? + 1;
    if p_end > run_open
        || before[p_end..run_open].trim() != ""
        || before[run_end..].trim() != ""
        || before[p_open..p_end].ends_with("/>")
        || before[run_open..run_end].ends_with("/>")
    {
        return None; // something else rides in the holder before the table (or self-closing tag) — keep the AST path
    }
    Some((
        format!("{}{}", &before[p_open..p_end], &before[run_open..run_end]),
        tbl.to_string(),
    ))
}

/// Splice the first emitted block's `<hp:p>` BODY into the section's stub paragraph (the Skeleton's
/// lone secPr-carrying `<hp:p>`), transplanting the emitted open-tag attrs (paraPrIDRef/styleIDRef/
/// pageBreak) onto the stub. Returns false (→ caller appends normally) if `piece` isn't a single
/// `<hp:p …>…</hp:p>` or the stub can't be located. See the call site for why (054 stub blank line).
fn merge_first_block_into_stub(s: &mut String, piece: &str) -> bool {
    if !piece.starts_with("<hp:p ") || !piece.ends_with("</hp:p>") {
        return false;
    }
    let Some(open_end) = piece.find('>').map(|i| i + 1) else {
        return false;
    };
    let body = &piece[open_end..piece.len() - "</hp:p>".len()];

    // Patch the stub's open tag (the FIRST <hp:p in the section — the Skeleton base has exactly one).
    let Some(stub_start) = s.find("<hp:p") else {
        return false;
    };
    let Some(stub_open_end) = s[stub_start..].find('>').map(|i| stub_start + i + 1) else {
        return false;
    };
    let mut stub_tag = s[stub_start..stub_open_end].to_string();
    for attr in ["paraPrIDRef", "styleIDRef", "pageBreak"] {
        if let Some(v) = first_attr(&piece[..open_end], attr) {
            stub_tag = synth::set_attr(&stub_tag, attr, v);
        }
    }
    let new_open_end = stub_start + stub_tag.len();
    s.replace_range(stub_start..stub_open_end, &stub_tag);

    // Insert the body before the STUB's own close tag — found by DEPTH scan, because the stub can
    // contain nested <hp:p> by then (a spliced header/footer ctrl carries a subList of paragraphs;
    // naively taking the first </hp:p> would inject the body into that subList).
    let Some(close) = paragraph_close_at(s, new_open_end) else {
        return false;
    };
    let own = stub_runs_beside(&s[new_open_end..close], first_attr(body, "charPrIDRef"));
    s.replace_range(new_open_end..close, &(own + body));
    true
}

/// The stub's runs once real content (whose first character is `char_ref`) joins its paragraph. A line is as tall as its
/// largest character and a run without text counts, so the section setup and the page number take that
/// character. The stub's line record is the blank page's: one record in a document without any reads as "Hangul
/// laid this out".
fn stub_runs_beside(stub: &str, char_ref: Option<&str>) -> String {
    let stub = strip_linesegarray(stub);
    let Some(char_ref) = char_ref else {
        return stub;
    };
    let mut out = String::with_capacity(stub.len());
    let (mut rest, mut nested) = (stub.as_str(), 0usize);
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>').map(|i| start + i + 1) else {
            break;
        };
        let tag = &rest[start..end];
        out.push_str(&rest[..start]);
        // The paragraphs of a header or footer keep their own.
        if tag.starts_with("<hp:subList") && !tag.ends_with("/>") {
            nested += 1;
        } else if tag == "</hp:subList>" {
            nested = nested.saturating_sub(1);
        }
        if nested == 0 && tag.starts_with("<hp:run ") {
            out.push_str(&synth::set_attr(tag, "charPrIDRef", char_ref));
        } else {
            out.push_str(tag);
        }
        rest = &rest[end..];
    }
    out + rest
}

/// Byte offset of the `</hp:p>` closing the paragraph whose open tag ends at `from` — depth-scans
/// nested `<hp:p`/`</hp:p>` pairs (subLists inside ctrl/table content). `None` if unbalanced.
fn paragraph_close_at(s: &str, from: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = from;
    while depth > 0 {
        let open = s[idx..].find("<hp:p ").map(|p| idx + p);
        let close = s[idx..].find("</hp:p>").map(|p| idx + p)?;
        if let Some(o) = open.filter(|&o| o < close) {
            depth += 1;
            idx = o + "<hp:p ".len();
        } else {
            depth -= 1;
            if depth == 0 {
                return Some(close);
            }
            idx = close + "</hp:p>".len();
        }
    }
    None
}

/// #697 — bring the `<hp:pic>`s of a paragraph written back from its original bytes to the model's sizes; the
/// rest of each picture (crop, effects, placement) stays. The stored line layout goes: a line holding a
/// picture is as tall as it. `None` = every size is the original's.
fn fit_pics(xml: &str, p: &Paragraph) -> Option<String> {
    let images: Vec<&ImageRef> = p
        .runs
        .iter()
        .flat_map(|r| &r.content)
        .filter_map(|i| match i {
            Inline::Image(im) => Some(im),
            _ => None,
        })
        .collect();
    if images.is_empty() {
        return None;
    }
    let mut pics: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while let Some(a) = xml[at..].find("<hp:pic ").map(|i| at + i) {
        const CLOSE: &str = "</hp:pic>";
        at = a + xml[a..].find(CLOSE)? + CLOSE.len();
        pics.push((a, at));
    }
    let of = |im: &ImageRef| {
        let same = |&&(a, b): &&(usize, usize)| {
            first_attr(&xml[a..b], "binaryItemIDRef") == Some(im.bin_ref.as_str())
        };
        let mut found = pics.iter().filter(same);
        found.next().filter(|_| found.next().is_none()).copied()
    };
    // In document order when they are the paragraph's own; else (a table's pictures are in there too) by name.
    let paired = images.len() == pics.len();
    let mut edits: Vec<(usize, usize, String)> = images
        .iter()
        .enumerate()
        .filter_map(|(i, im)| {
            let (a, b) = if paired { pics[i] } else { of(im)? };
            Some((
                a,
                b,
                resize_pic(&xml[a..b], im.width.max(1), im.height.max(1))?,
            ))
        })
        .collect();
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = xml.to_string();
    for (a, b, pic) in edits {
        out.replace_range(a..b, &pic);
    }
    Some(if out.contains("<hp:tbl") {
        out
    } else {
        strip_linesegarray(&out)
    })
}

/// A `<hp:pic>` at another display size: its size elements, its center and the scale and offsets of its
/// drawing matrices. The original image's size, crop and effects are in their own units and stay. `None` when
/// it already has that size (or states none).
fn resize_pic(pic: &str, w: i32, h: i32) -> Option<String> {
    fn number(el: &str, name: &str) -> Option<f64> {
        first_attr(el, name)?.trim().parse().ok()
    }
    /// Rewrite the first `<name …>` tag.
    fn tag(s: &mut String, name: &str, edit: impl Fn(&str) -> String) {
        let open = format!("<{name} ");
        if let Some(a) = s.find(&open) {
            if let Some(b) = s[a..].find('>').map(|i| a + i + 1) {
                let el = edit(&s[a..b]);
                s.replace_range(a..b, &el);
            }
        }
    }
    let size = &pic[pic.find("<hp:sz ")?..];
    let (w0, h0) = (number(size, "width")?, number(size, "height")?);
    if w0 <= 0.0 || h0 <= 0.0 || (w0, h0) == (f64::from(w), f64::from(h)) {
        return None;
    }
    let (rw, rh) = (f64::from(w) / w0, f64::from(h) / h0);
    let whole = |v: f64| (v.round() as i64).to_string();
    let sized = |el: &str, w: f64, h: f64| {
        synth::set_attr(
            &synth::set_attr(el, "width", &whole(w)),
            "height",
            &whole(h),
        )
    };
    let mut out = pic.to_string();
    tag(&mut out, "hp:sz", |el| {
        sized(el, f64::from(w), f64::from(h))
    });
    // 0 = drawn at the display size.
    tag(&mut out, "hp:curSz", |el| {
        match (number(el, "width"), number(el, "height")) {
            (Some(cw), Some(ch)) if cw > 0.0 && ch > 0.0 => sized(el, cw * rw, ch * rh),
            _ => sized(el, f64::from(w), f64::from(h)),
        }
    });
    let scaled = |el: &str, name: &str, by: f64, round: bool| match number(el, name) {
        Some(v) if v != 0.0 => {
            let v = v * by;
            let text = if round {
                whole(v)
            } else {
                ((v * 1e6).round() / 1e6).to_string()
            };
            synth::set_attr(el, name, &text)
        }
        _ => el.to_string(),
    };
    tag(&mut out, "hp:rotationInfo", |el| {
        scaled(&scaled(el, "centerX", rw, true), "centerY", rh, true)
    });
    for (name, x, y) in [
        ("hc:transMatrix", "e3", "e6"),
        ("hc:scaMatrix", "e1", "e5"),
        ("hc:rotMatrix", "e3", "e6"),
    ] {
        tag(&mut out, name, |el| {
            scaled(&scaled(el, x, rw, false), y, rh, false)
        });
    }
    Some(out)
}

/// Re-emit an EDITED simple paragraph in place: keep its original `<hp:p …>` open tag verbatim
/// (preserves id/paraPrIDRef/styleIDRef/pageBreak/… attrs), and rebuild the run content from the
/// AST. Each run references a synthesized charPr if it was re-formatted (`char_shape` interned),
/// else its original `charPrIDRef`. Simple paragraphs have no `<hp:linesegarray>` to preserve.
/// CONTRACT: only `Inline::Text` survives here (other inlines are filtered out below), so the
/// caller MUST keep `Inline::Raw`-bearing paragraphs off this path (see `patch_section_xml`) or
/// the verbatim object would be silently dropped.
/// Patch a `<hp:p …>` open tag's `paraPrIDRef`/`styleIDRef` for a SetParaPr/ApplyStyle edit. The
/// tag is rewritten ONLY when the paragraph carries a synthesized para_shape or a named style — a
/// runs-only edit (SetCharPr/InsertText/DeleteRange) leaves it byte-identical to the original.
fn patch_para_open_tag(open: &str, p: &Paragraph, plan: &SynthPlan) -> String {
    let style_ref = p.style_name.as_deref().and_then(|n| plan.style_map.get(n));
    let mut out = open.to_string();
    // paraPrIDRef: a synthesized para_shape (non-default) wins over the style's paraPr.
    if let Some(pr) = plan.para_ref.get(&p.para_shape) {
        out = synth::set_attr(&out, "paraPrIDRef", pr);
    } else if let Some(sr) = style_ref {
        out = synth::set_attr(&out, "paraPrIDRef", &sr.para_pr);
    }
    if let Some(sr) = style_ref {
        out = synth::set_attr(&out, "styleIDRef", &sr.id);
    }
    out
}

/// Re-emit a DIRTY structural (non-simple) paragraph: keep its ENTIRE body byte-verbatim (so
/// secPr/ctrl/pic/equation/tbl survive exactly) and patch ONLY the open-tag attributes. Body
/// edits (SetCharPr/run/text) are refused upstream on non-simple paragraphs, so a dirty non-simple
/// paragraph reaching here is guaranteed to be a SetParaPr/ApplyStyle (open-tag-only) change.
fn reemit_paragraph_open_only(orig_para: &str, p: &Paragraph, plan: &SynthPlan) -> String {
    let open_end = orig_para.find('>').map(|i| i + 1).unwrap_or(0);
    let open = patch_para_open_tag(&orig_para[..open_end], p, plan);
    format!("{open}{}", &orig_para[open_end..])
}

/// #483 — re-emit a paragraph whose BODY is untouched since parse and whose shape changed: the open
/// tag gets the new `paraPrIDRef`, the body rides byte-verbatim. When the new shape changes line
/// layout (align · line spacing) and the id really changed, the stale `<hp:linesegarray>` layout cache
/// is dropped (한/글 recomputes it — the same rule the simple lane follows).
fn reemit_paragraph_shape_only(orig_para: &str, p: &Paragraph, plan: &SynthPlan) -> String {
    let open_end = orig_para.find('>').map(|i| i + 1).unwrap_or(0);
    let open = patch_para_open_tag(&orig_para[..open_end], p, plan);
    let body = &orig_para[open_end..];
    if open != orig_para[..open_end] && plan.relayout_para.contains(&p.para_shape) {
        format!("{open}{}", strip_linesegarray(body))
    } else {
        format!("{open}{body}")
    }
}

fn reemit_paragraph(orig_para: &str, p: &Paragraph, plan: &SynthPlan) -> String {
    let open_end = orig_para.find('>').map(|i| i + 1).unwrap_or(0);
    let mut out = String::with_capacity(orig_para.len() + 32);
    out.push_str(&patch_para_open_tag(&orig_para[..open_end], p, plan));
    if p.runs.is_empty() {
        out.push_str(EMPTY_RUN_XML);
    }
    let mut writer = text_writer(&p.runs, &[&orig_para[open_end..]], plan);
    for run in &p.runs {
        out.push_str(&emit_text_run(run, plan, &mut writer));
    }
    out.push_str("</hp:p>");
    out
}

/// #691 — the writer for `runs` = the new text of a paragraph whose original text is in `pieces`.
fn text_writer<'a>(runs: &[Run], pieces: &[&'a str], plan: &SynthPlan) -> TextWriter<'a> {
    let text: String = runs.iter().map(run_text).collect();
    TextWriter::following(pieces, &text, plan.wide_blank_is_element)
}

/// A run's text (its non-text inlines left out).
fn run_text(run: &Run) -> String {
    run.content
        .iter()
        .filter_map(|i| match i {
            Inline::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

/// The placeholder run a paragraph gets when its run list came back empty — a `<hp:p>` with no
/// `<hp:run>` is not something 한/글 accepts.
const EMPTY_RUN_XML: &str = "<hp:run charPrIDRef=\"0\"><hp:t></hp:t></hp:run>";

/// One AST run → `<hp:run charPrIDRef=…><hp:t>…</hp:t></hp:run>`. The ref is the synthesized charPr
/// when the run was re-formatted, else its original `charPrIDRef`, else (#547) the original header id
/// of its pool shape — a run that never had an open tag (`SetParagraphText` builds a fresh run that
/// keeps the shape INDEX but not the id) must not fall back to `"0"`. The run's own id stays ahead of
/// the pool table so an untouched run keeps its exact bytes (the pool maps a value to ONE id; a header
/// can hold equal-valued duplicates). Non-text inlines are FILTERED — callers must keep object-bearing
/// runs off this path. `writer` writes the paragraph's text, so its runs come here in order.
fn emit_text_run(run: &Run, plan: &SynthPlan, writer: &mut TextWriter) -> String {
    let cref = plan
        .char_ref
        .get(&run.char_shape)
        .cloned()
        .or_else(|| run.char_ref.clone())
        .or_else(|| plan.pool_char_ref.get(&run.char_shape).cloned())
        .unwrap_or_else(|| "0".to_string());
    format!(
        "<hp:run charPrIDRef=\"{cref}\"><hp:t>{}</hp:t></hp:run>",
        writer.xml(&run_text(run))
    )
}

/// Re-emit an EDITED **structural** paragraph by splicing ONLY its text-run byte range (W4.2).
///
/// A section's first `<hp:p>` hosts `<hp:secPr>` (page geometry, footnote shape, page borders) so it
/// is never `simple`; its title text used to be uneditable because the only alternative lane keeps
/// the whole body verbatim. Here we keep the body verbatim EXCEPT the parser-computed
/// [`TextZone`] — the contiguous, object-free `<hp:run>` sequence — which is rebuilt from the AST.
/// Same discipline as the table lane splicing one `<hp:tc>` inside an otherwise verbatim `<hp:tbl>`.
///
/// Returns `None` (→ caller falls back to open-tag-only, i.e. the edit is refused at save time the
/// way it used to be refused at op time) whenever the recorded zone does not check out against the
/// actual bytes — a stale span must degrade, never corrupt.
fn reemit_paragraph_text_zone(
    orig_para: &str,
    src: &ParaSource,
    p: &Paragraph,
    plan: &SynthPlan,
) -> Option<String> {
    let z = src.text_zone.filter(|z| z.text_edited)?;
    let (lo, hi) = z.runs;
    if lo > hi || hi > p.runs.len() {
        return None;
    }
    // Only Text may be rebuilt here — an object that drifted into the window would be dropped.
    if p.runs[lo..hi]
        .iter()
        .any(|r| r.content.iter().any(|i| !matches!(i, Inline::Text(_))))
    {
        return None;
    }
    // Zone span → paragraph-relative, then verify it really addresses `<hp:run>…</hp:run>` here.
    let s0 = z.span.0.checked_sub(src.span.0)?;
    let e0 = z.span.1.checked_sub(src.span.0)?;
    let open_end = orig_para.find('>').map(|i| i + 1)?;
    let addressable = open_end <= s0
        && s0 < e0
        && e0 <= orig_para.len()
        && orig_para.is_char_boundary(s0)
        && orig_para.is_char_boundary(e0)
        && orig_para[s0..].starts_with("<hp:run")
        && orig_para[..e0].ends_with("</hp:run>");
    if !addressable {
        return None;
    }

    let mut out = String::with_capacity(orig_para.len() + 32);
    out.push_str(&patch_para_open_tag(&orig_para[..open_end], p, plan));
    out.push_str(&orig_para[open_end..s0]); // secPr/ctrl/objects before the text — verbatim
    if lo == hi {
        out.push_str(EMPTY_RUN_XML);
    }
    let mut writer = text_writer(&p.runs[lo..hi], &[&orig_para[s0..e0]], plan);
    for run in &p.runs[lo..hi] {
        out.push_str(&emit_text_run(run, plan, &mut writer));
    }
    // The tail keeps its objects but DROPS `<hp:linesegarray>`: it is layout cache for the text we
    // just replaced, and the `simple` lane omits it for exactly the same reason (한/글 recomputes).
    out.push_str(&strip_linesegarray(&orig_para[e0..]));
    Some(out)
}

/// Re-emit an edited body paragraph whose text is mixed with elements (#712): the open tag as always, the text from the
/// model, every element byte-verbatim at its character position. `None` = its text was not edited, or the recorded
/// places do not check out against the bytes — the caller then keeps the body as it was.
fn reemit_paragraph_among_elements(
    original: &str,
    src: &ParaSource,
    p: &Paragraph,
    plan: &SynthPlan,
) -> Option<String> {
    if !src.elements_edited || !src.edits_around_elements() {
        return None;
    }
    let (a, b) = src.span;
    let open_end = a + original.get(a..b)?.find('>')? + 1;
    let mut at = open_end;
    // Its own come in order; the others came with a paragraph joined to this one.
    for e in &src.elements {
        if !original.get(e.span.0..e.span.1)?.starts_with('<') {
            return None;
        }
        if (a..b).contains(&e.span.0) {
            if e.span.0 < at || e.span.1 > b {
                return None;
            }
            at = e.span.1;
        }
    }
    let element = |e: &CellElement| original[e.span.0..e.span.1].to_string();
    // The same order as [`emit_text_run`]; a run that kept its shape from the file has its id there.
    let cref = |shape: usize| {
        let read = p
            .runs
            .iter()
            .find(|r| r.char_shape == shape && r.char_ref.is_some());
        let made = plan.char_ref.get(&shape).cloned();
        made.or_else(|| read.and_then(|r| r.char_ref.clone()))
            .or_else(|| plan.pool_char_ref.get(&shape).cloned())
            .unwrap_or_else(|| "0".into())
    };
    let among = Among {
        elements: &src.elements,
        at: open_end,
        wide_blank_is_element: plan.wide_blank_is_element,
    };
    let open = patch_para_open_tag(&original[a..open_end], p, plan);
    Some(write_text_among(
        open,
        &original[open_end..b],
        p,
        among,
        &element,
        &cref,
    ))
}

/// Remove every `<hp:linesegarray>…</hp:linesegarray>` (stale layout cache) from a verbatim tail.
fn strip_linesegarray(tail: &str) -> String {
    const OPEN: &str = "<hp:linesegarray";
    const CLOSE: &str = "</hp:linesegarray>";
    let mut out = String::with_capacity(tail.len());
    let mut rest = tail;
    while let Some(i) = rest.find(OPEN) {
        let after = &rest[i..];
        // Exact tag name only (`<hp:linesegarrayX` must not match).
        if !after[OPEN.len()..].starts_with(['>', '/', ' ', '\t', '\r', '\n']) {
            out.push_str(&rest[..i + OPEN.len()]);
            rest = &rest[i + OPEN.len()..];
            continue;
        }
        let Some(gt) = after.find('>') else { break }; // truncated XML — leave the rest untouched
        let end = if after[..gt].ends_with('/') {
            i + gt + 1 // `<hp:linesegarray/>`
        } else {
            match after.find(CLOSE) {
                Some(j) => i + j + CLOSE.len(),
                None => break,
            }
        };
        out.push_str(&rest[..i]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// A placed table cell ready to emit (origin position + span + content + border/fill + padding).
/// `content` holds the cell's FULL block sequence — paragraphs AND nested tables, recursively — so
/// multi-paragraph cells and tables-within-cells (both common in real .hwp) survive in full.
struct PlacedCell {
    row: usize,
    col: usize,
    col_span: usize,
    row_span: usize,
    content: Vec<EmitBlock>,
    /// Canonical [`bf_key`] of the cell's borders+shade, or `None` → the default table borderFill.
    bf_key: Option<String>,
    /// Cell-OWN padding `[l, r, t, b]` (HWPUNIT, → `hasMargin="1"` + `<hp:cellMargin>`); `None` →
    /// inherit the table default.
    padding: Option<[i32; 4]>,
    /// 저장된 셀 실폭(HWPUNIT). `None` = 모름 → 열 격자 합으로 대체 (이슈 074).
    width: Option<i32>,
    /// OWPML 제목 셀 as parsed ([`Cell::header`]) — written back as is for a source table
    /// ([`EmitTable::title_cells_known`]).
    header: bool,
    /// [`Cell::attrs`].
    attrs: Option<Box<CellAttrs>>,
}

/// One piece of a paragraph's run sequence, in document order. `Text` is a formatted text run;
/// `Ctrl` is verbatim run-level control XML (e.g. `<hp:ctrl><hp:fieldBegin…/></hp:ctrl>` or a
/// footnote/endnote marker) emitted inside its own `<hp:run>`. (SEAM A: lets inline markers ride
/// the same emit path as text — a Text-only paragraph emits byte-identically to before.)
enum RunPiece {
    /// (text, char_shape index) → `<hp:run charPrIDRef=…><hp:t>text</hp:t></hp:run>`.
    Text(String, usize),
    /// Verbatim run-body XML → `<hp:run charPrIDRef="0">{xml}</hp:run>`.
    Ctrl(String),
    /// An INLINE 수식 (a run-level `<hp:equation>` beside text) — needs a unique element id, so it is
    /// rendered at emit time like [`RunPiece::Note`], not pre-rendered.
    Equation(EquationRef),
    /// An INLINE 그림 (a run-level `<hp:pic>` beside text). Image-ONLY paragraphs still use
    /// [`EmitBlock::Image`]; mixed hosts (issue 82) must not drop their text.
    Image(ImageRef),
    /// A table that stands in this paragraph beside its text or another table ([`Table::host_offset`]).
    Table(Box<EmitTable>),
    /// A foot/endnote whose body is emitted (via `emit_cell_content`) into a `<hp:subList>` inside
    /// the note ctrl — needs the emit context, so it's rendered at emit time, not pre-rendered.
    Note {
        kind: NoteKind,
        number: u16,
        prefix: u16,
        suffix: u16,
        inst: u32,
        body: Vec<EmitBlock>,
    },
}

/// A table ready to emit, carrying every captured real value (issue 054, F2): per-column widths,
/// per-row stored heights, table-default cell padding, outer margins, and the outline borderFill.
/// Each `Vec`/`Option` empty/`None` ⇒ the emitter falls back to the legacy synthetic constants, so
/// editor-inserted tables (which capture nothing) emit byte-identically to pre-F2.
struct EmitTable {
    rows: usize,
    cols: usize,
    cells: Vec<PlacedCell>,
    /// Captured per-column widths (HWPUNIT, `cols` entries); empty ⇒ uniform columns.
    col_widths: Vec<i32>,
    /// Captured per-row stored heights (HWPUNIT, `rows` entries; a `0` slot = content-sized row);
    /// empty/malformed ⇒ the legacy uniform `RH` per row.
    row_heights: Vec<i32>,
    /// Table-default cell padding `[l, r, t, b]` (→ `<hp:inMargin>`); `None` ⇒ legacy 510/141.
    padding: Option<[i32; 4]>,
    /// Outer margins `[l, r, t, b]` (→ `<hp:outMargin>`); `None` = unknown ⇒ the legacy 283 box (an
    /// editor-inserted table has no captured margins). See [`emit_outer_margin`].
    outer_margin: Option<[i32; 4]>,
    /// Canonical [`bf_key`] of the table's OUTLINE borders (표 외곽), `None` ⇒ reuse the document's
    /// existing table borderFill (pre-F2 behavior).
    bf_key: Option<String>,
    /// 쪽 나누기 앞에서 on the table's wrapper `<hp:p>` — inherited from an ELIDED pure table-anchor
    /// paragraph (see [`emit_blocks`]) so a forced break on a table survives the round-trip.
    page_break: bool,
    /// 이슈 247 — 이 표의 `row_heights` 가 **정확값**인가(`.hwp` 저장 레이아웃), 아니면 바닥인가.
    ///
    /// `<hp:tbl noAdjust>` 로 나간다. 예전에는 `0`(자동 맞춤) 을 하드코딩해서, `.hwp` 의 정확한 행
    /// 높이를 HWPX 로 내보내면 그 사실이 사라졌다 — 다시 열면 행이 내용만큼 자라 쪽수가 늘었다
    /// (`roundtrip_pages`: benchmark1 18쪽 → 19쪽). 아는 것을 적어야 왕복이 성립한다.
    fixed_row_heights: bool,
    /// A-3: the header row was explicitly turned off (`Table::repeat_header_off`) → `repeatHeader="0"`
    /// and no `header="1"` cells. False keeps the legacy header first row.
    header_off: bool,
    /// A source table ([`Table::title_cells_known`]): its cells' 제목 셀 flags are written as parsed
    /// instead of the legacy "first row = header" — re-emitting it must not turn a plain first row into
    /// a repeating title row (or drop real ones).
    title_cells_known: bool,
    /// #440 — the holder `<hp:p>`'s paragraph shape (`Table::holder_para_shape`); `None` ⇒ the
    /// section fallback `paraPrIDRef` (legacy).
    holder_para: Option<usize>,
    /// #696 — the holder run's char shape (`Table::holder_char_shape`); `None` ⇒ the section fallback.
    holder_char: Option<usize>,
    /// #360 — page-number controls to write in the holder's run, before the table.
    holder_marks: String,
    /// #441 — `<hp:pos treatAsChar>`; `true` = the legacy inline table.
    treat_as_char: bool,
    /// #467 — floating placement (`Table::float_placement`); `None` = the legacy inline `<hp:pos>`.
    float: Option<TableFloat>,
    /// #483 — `<hp:tbl pageBreak>` token (`CELL` unless `SetTableProps` set it).
    tbl_page_break: &'static str,
    /// #543 — the table's caption (`Table::caption`) → `<hp:caption>`; `None` = none (byte-stable with
    /// earlier output).
    caption: Option<EmitCaption>,
}

/// #543 — a [`TableCaption`] ready to write as `<hp:caption side fullSz width gap lastWidth>` — the
/// attributes the HWPX parser reads back into the same fields.
struct EmitCaption {
    side: &'static str,
    full_sz: bool,
    width: i32,
    gap: i32,
    last_width: i32,
    content: Vec<EmitBlock>,
}

impl EmitCaption {
    fn of(caption: &TableCaption) -> Self {
        EmitCaption {
            side: match caption.position {
                TableCaptionPosition::Left => "LEFT",
                TableCaptionPosition::Right => "RIGHT",
                TableCaptionPosition::Top => "TOP",
                TableCaptionPosition::Bottom => "BOTTOM",
            },
            full_sz: caption.include_margin,
            width: caption.width.max(0),
            gap: caption.spacing.max(0),
            last_width: caption.max_width.max(0),
            content: emit_blocks(&caption.blocks),
        }
    }
}

/// #483 — the placement an emitted table writes: `SetTableProps` (`Table::props_override`) over the
/// table's own fields. Returns `(treat_as_char, header_off, pageBreak token)`.
fn table_emit_props(t: &Table) -> (bool, bool, &'static str) {
    let o = &t.props_override;
    (
        o.treat_as_char
            .or(t.treat_as_char)
            .unwrap_or(t.flow_placement.is_none()),
        // A source table writes its own `repeatHeader` back (`0` stays `0`).
        o.repeat_header
            .map(|on| !on)
            .unwrap_or(t.repeat_header_off || (t.title_cells_known && !t.repeat_first_row)),
        o.page_break
            .or(t.page_break)
            .map_or("CELL", TablePageBreak::token),
    )
}

/// The `<hp:pos>` an emitted table writes: its place over the text, or — unless it goes out 글자처럼 취급 — the one a
/// binary table has in the text flow.
fn emit_placement(t: &Table) -> Option<TableFloat> {
    t.float_placement
        .clone()
        .or_else(|| t.flow_placement.clone().filter(|_| !table_emit_props(t).0))
}

/// A dirty block ready to serialize: a paragraph, a table, or an embedded image.
enum EmitBlock {
    /// `page_break` = the paragraph's 쪽 나누기 앞에서 (`hp:p pageBreak`): the lift captures it from
    /// the .hwp (forced chapter-heading breaks — how gov templates paginate), and dropping it on
    /// re-emission collapsed the reopened page count (054 measured: benchmark.hwp 8 breaks → 1).
    /// Emitting it is the serializer half of fidelity gap #10 (the capture half already existed),
    /// pulled forward because 054's round-trip page-preservation acceptance requires it.
    Para {
        para_shape: usize,
        style: Option<String>,
        runs: Vec<RunPiece>,
        page_break: bool,
        /// [`Paragraph::line_records`] — a cell paragraph's only.
        lines: Vec<LineRecord>,
    },
    Table(Box<EmitTable>),
    /// An image, emitted as a `<hp:pic>` wrapped in its own paragraph ([`pic_xml`]). The paragraph and its
    /// run keep their own shapes (#696) — the line a picture stands in is spaced and aligned by them.
    Image {
        image: ImageRef,
        para_shape: usize,
        char_shape: usize,
    },
    /// A 수식, emitted as `<hp:equation>` wrapped in its own paragraph (the script is verbatim).
    Equation(EquationRef),
}

/// Whether a block is a dirty *APPENDED* block (false if untouched OR if it is an in-place-edited
/// existing paragraph — those carry `source` and are replaced surgically, not appended).
fn dirty_appended(b: &Block) -> bool {
    match b {
        Block::Paragraph(p) => p.dirty.is_dirty() && p.source.is_none(),
        // Frame-transparent (issue 060): recurse so a wrapper with only inner-table dirt is still
        // considered dirty here. In practice such a wrapper is handled in place by
        // `table_inplace_edits` and thus skipped before this is reached (it carries a src_span);
        // recursing keeps the gate consistent and avoids a silent drop otherwise.
        Block::Table(_) => b.any_dirty(),
    }
}

/// Project a `Block` to an `EmitBlock` UNCONDITIONALLY (the dirty gate lives in [`dirty_emit`]).
/// Used for cell content, which is always emitted in full when its enclosing table is — recursing
/// into nested tables.
fn paragraph_has_visible_text(p: &Paragraph) -> bool {
    p.runs.iter().flat_map(|r| &r.content).any(|i| match i {
        // U+FFFC is the picture/equation control placeholder, not author text.
        Inline::Text(t) => t.chars().any(|c| c != '\u{FFFC}' && !c.is_whitespace()),
        _ => false,
    })
}

fn project_block(b: &Block) -> EmitBlock {
    match b {
        // Image-ONLY paragraph (no author text) → EmitBlock::Image. Mixed hosts — a picture
        // control riding on a real text paragraph (issue 82 .hwp lift) — fall through to Para
        // so the text is not dropped ("사용자 콘텐츠 삭제 금지"). Same guard as equations.
        Block::Paragraph(p)
            if p.runs
                .iter()
                .flat_map(|r| &r.content)
                .any(|i| matches!(i, Inline::Image(_)))
                && !paragraph_has_visible_text(p) =>
        {
            let (im, char_shape) = p
                .runs
                .iter()
                .flat_map(|r| r.content.iter().map(|i| (i, r.char_shape)))
                .find_map(|(i, shape)| match i {
                    Inline::Image(im) => Some((im, shape)),
                    _ => None,
                })
                .expect("guard guarantees an image");
            EmitBlock::Image {
                image: im.clone(),
                para_shape: p.para_shape,
                char_shape,
            }
        }
        // An equation-ONLY paragraph → EmitBlock::Equation (also before the text path). The .hwp lift
        // emits every 수식 as its own object paragraph, so this is its shape.
        //
        // ⚠️ The "no visible text" guard is load-bearing since the HWPX parser started reading
        // `<hp:equation>`: there a 수식 sits INSIDE a run next to real text, and this branch keeps only
        // the equation — a mixed paragraph would silently lose its text ("사용자 콘텐츠 삭제 금지").
        // Mixed paragraphs fall through to the Para path, where `para_runs` emits the equation as an
        // inline ctrl piece in document order, so nothing is dropped either way.
        Block::Paragraph(p)
            if p.runs
                .iter()
                .flat_map(|r| &r.content)
                .any(|i| matches!(i, Inline::Equation(_)))
                && !p
                    .runs
                    .iter()
                    .flat_map(|r| &r.content)
                    .any(|i| matches!(i, Inline::Text(t) if !t.trim().is_empty())) =>
        {
            let eq = p
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .find_map(|i| match i {
                    Inline::Equation(eq) => Some(eq),
                    _ => None,
                })
                .expect("guard guarantees an equation");
            EmitBlock::Equation(eq.clone())
        }
        Block::Paragraph(p) => EmitBlock::Para {
            para_shape: p.para_shape,
            style: p.style_name.clone(),
            runs: para_runs(p),
            page_break: p.page_break_before,
            lines: p.line_records.clone(),
        },
        Block::Table(t) => EmitBlock::Table(Box::new(EmitTable {
            rows: t.rows.max(1),
            cols: t.cols.max(1),
            cells: placed_cells(t),
            col_widths: t.col_widths.clone(),
            row_heights: t.row_heights.clone(),
            padding: t.padding,
            outer_margin: emit_outer_margin(t),
            bf_key: bf_spec(&t.borders, None, None).map(|s| bf_key(&s)),
            page_break: false, // set by emit_blocks when an elided anchor carried a break
            fixed_row_heights: t.fixed_row_heights,
            header_off: table_emit_props(t).1,
            title_cells_known: t.title_cells_known,
            holder_para: t.holder_para_shape,
            holder_char: t.holder_char_shape,
            holder_marks: String::new(),
            treat_as_char: table_emit_props(t).0,
            float: emit_placement(t),
            tbl_page_break: table_emit_props(t).2,
            caption: t.caption.as_ref().map(EmitCaption::of),
        })),
    }
}

/// Project a block sequence to [`EmitBlock`]s, ELIDING pure table-anchor paragraphs. The .hwp lift
/// emits `앵커 문단 + Block::Table` per table, and the table emission creates its OWN wrapper
/// `<hp:p>` — so also emitting the (empty) anchor paragraph would grow a spurious blank LINE per
/// table per round-trip (054 measured: benchmark1 +67 blocks → 18p ballooned past 20p). Skipping it
/// keeps the reopened block stream 1:1 with the original lift's; a skipped anchor's forced page
/// break rides on the next table's wrapper.
///
/// the skipped anchor's PARAGRAPH SHAPE rides on its tables' wrappers too (`holder_para`), or
/// every converted table host fell back to the base `paraPrIDRef` (0) and lost its alignment and spacing.
/// The `.hwp` order puts the anchor BEFORE its tables (`[앵커, 표, 표…]`); the HWPX parser puts it AFTER
/// (`[표, 표…, 앵커]`, provenance Hwpx). A table that already names its holder (an inserted table) keeps it.
fn emit_blocks(blocks: &[Block]) -> Vec<EmitBlock> {
    let mut out = Vec::new();
    let mut pending_pb = false;
    let mut pending_marks = String::new(); // page-number controls of a dropped anchor paragraph (#360)
    let mut hosted = 0; // tables already written in their paragraph
    for (i, b) in blocks.iter().enumerate() {
        if hosted > 0 {
            hosted -= 1;
            continue;
        }
        if let Some((para, tables)) = host_paragraph(blocks, i) {
            out.push(para);
            hosted = tables;
            continue;
        }
        if let Block::Paragraph(p) = b {
            if is_pure_table_anchor(p) {
                pending_pb |= p.page_break_before;
                pending_marks.extend(p.page_number_marks.iter().map(page_mark_xml));
                continue;
            }
        }
        let mut eb = project_block(b);
        if let EmitBlock::Table(t) = &mut eb {
            t.page_break = std::mem::take(&mut pending_pb);
            t.holder_marks = std::mem::take(&mut pending_marks);
            t.take_dropped_anchor(blocks, i);
        }
        out.push(eb);
    }
    out
}

/// Characters of a run's text as [`Table::host_offset`] counts them: U+FFFC marks an object, not text.
fn text_len(text: &str) -> usize {
    text.chars().filter(|c| *c != '\u{FFFC}').count()
}

/// `text` split after its first `at` characters ([`text_len`]).
fn split_text(text: &str, at: usize) -> (&str, &str) {
    let mut passed = 0;
    for (i, c) in text.char_indices() {
        if passed == at {
            return text.split_at(i);
        }
        passed += usize::from(c != '\u{FFFC}');
    }
    (text, "")
}

/// Paragraph `blocks[i]` with the tables that stand in it beside its text or each other ([`Table::host_offset`]), and how
/// many blocks after it those are. `None` when it hosts no such table.
fn host_paragraph(blocks: &[Block], i: usize) -> Option<(EmitBlock, usize)> {
    let Block::Paragraph(p) = &blocks[i] else {
        return None;
    };
    let tables: Vec<(usize, &Block)> = blocks[i + 1..]
        .iter()
        .map_while(|b| match b {
            Block::Table(t) => t.host_offset.map(|at| (at, b)),
            Block::Paragraph(_) => None,
        })
        .collect();
    if tables.is_empty() {
        return None;
    }
    let count = tables.len();
    let mut tables = tables.into_iter().peekable();
    let mut runs = Vec::new();
    let mut passed = 0; // text characters written so far
    let place = |b: &Block| match project_block(b) {
        EmitBlock::Table(t) => RunPiece::Table(t),
        _ => unreachable!("a table block projects to a table"),
    };
    for piece in para_runs(p) {
        let RunPiece::Text(text, shape) = piece else {
            runs.push(piece);
            continue;
        };
        let mut rest = text.as_str();
        while let Some((at, table)) =
            tables.next_if(|(at, _)| *at <= passed || *at < passed + text_len(rest))
        {
            let (head, tail) = split_text(rest, at.saturating_sub(passed));
            if !head.is_empty() {
                passed += text_len(head);
                runs.push(RunPiece::Text(head.to_string(), shape));
            }
            rest = tail;
            runs.push(place(table));
        }
        passed += text_len(rest);
        if !rest.is_empty() || text.is_empty() {
            runs.push(RunPiece::Text(rest.to_string(), shape));
        }
    }
    runs.extend(tables.map(|(_, table)| place(table)));
    Some((
        EmitBlock::Para {
            para_shape: p.para_shape,
            style: p.style_name.clone(),
            runs,
            page_break: p.page_break_before,
            lines: Vec::new(),
        },
        count,
    ))
}

impl EmitTable {
    /// The wrapper of table `blocks[i]` takes the shapes of the anchor paragraph it stands in for: Hangul spaces
    /// the table's line by that paragraph's line spacing and character size. Shapes the table names itself win.
    fn take_dropped_anchor(&mut self, blocks: &[Block], i: usize) {
        if self.holder_para.is_some() {
            return;
        }
        if let Some((para, char_shape)) = dropped_anchor_shape(blocks, i) {
            self.holder_para = Some(para);
            self.holder_char = self.holder_char.or(char_shape);
        }
    }
}

/// the para and char shape of the pure anchor paragraph that hosts table `blocks[i]` (dropped on emit): the
/// `.hwp` order puts it before the run of tables (`[앵커, 표, 표…]`), the HWPX parser after (`[표, 표…, 앵커]`,
/// provenance Hwpx). `None` = no such anchor (the wrapper keeps the base ref).
fn dropped_anchor_shape(blocks: &[Block], i: usize) -> Option<(usize, Option<usize>)> {
    let pure = |b: &Block, hwpx: bool| match b {
        Block::Paragraph(p)
            if is_pure_table_anchor(p)
                && (p.provenance.source == Some(SourceFormat::Hwpx)) == hwpx =>
        {
            Some((p.para_shape, p.runs.first().map(|r| r.char_shape)))
        }
        _ => None,
    };
    let before = blocks[..i]
        .iter()
        .rev()
        .find(|b| !matches!(b, Block::Table(_)))
        .and_then(|b| pure(b, false));
    before.or_else(|| {
        blocks[i..]
            .iter()
            .find(|b| !matches!(b, Block::Table(_)))
            .and_then(|b| pure(b, true))
    })
}

/// A paragraph that exists ONLY to anchor a table (the lift's `is_table_anchor` flag: hosts a table
/// control, no visible text). Defensive: any non-text inline (field marker/note/image) keeps it.
fn is_pure_table_anchor(p: &Paragraph) -> bool {
    p.is_table_anchor
        && !p.runs.iter().flat_map(|r| &r.content).any(|i| match i {
            Inline::Text(t) => !t.trim().is_empty(),
            _ => true,
        })
}

/// The `<hp:outMargin>` to write for `t`, `None` = unknown (→ the legacy 283 box).
///
/// A table read from a binary `.hwp` carries its 바깥 여백 — the binary stores it as a fixed field —
/// so all-zero there is a real value and is written as 0. Writing 283 instead made every such table
/// 566 HWPUNIT taller after conversion, enough to push a table onto the next page (#537).
///
/// "Read from a `.hwp`" = `provenance.source == Hwp5` AND the table-default padding was captured
/// (`padding.is_some()`): both `.hwp` readers capture padding together with the margins (054 F2),
/// while a JSX projection keeps the Hwp5 provenance but drops both (its margins are unknown, not
/// zero). Any other table keeps the old reading: all-zero = nothing captured (an editor-inserted
/// table, a JSX table, or HWPX input whose `<hp:outMargin>` was absent).
/// ⚠️ The rhwp lift also stamps Hwp5 on HWPX bytes it lifts; Hangul writes `<hp:outMargin>` on every
/// table, so all-zero there is real too.
fn emit_outer_margin(t: &Table) -> Option<[i32; 4]> {
    let m = [
        t.outer_margin_left,
        t.outer_margin_right,
        t.outer_margin_top,
        t.outer_margin_bottom,
    ];
    let captured = t.provenance.source == Some(SourceFormat::Hwp5) && t.padding.is_some();
    (captured || m.iter().any(|&v| v != 0)).then_some(m)
}

/// #537 — bake the rows a `.hwp` table grows for its stored lines into its stored heights, in place and
/// recursively (cells' and captions' tables too). A `.hwp` → HWPX conversion writes `noAdjust="1"` (exact
/// heights) and does not carry the stored lines, so without this the reopened document would clip again
/// what the original draws. Same rows, same rule as the typesetter (`Table::grow_fixed_rows` — stored
/// lines, capped at the stored object height; `CELL_PAD_DEFAULT` for a cell that declares no padding).
/// Runs BEFORE the conversion marks every block dirty — an edited cell (dirty before that) is not
/// baked: its need is a laid-out height and this writer does no layout.
fn bake_stored_line_rows(blocks: &mut [Block]) {
    for b in blocks {
        let Block::Table(t) = b else { continue };
        for c in &mut t.cells {
            bake_stored_line_rows(&mut c.blocks);
        }
        if let Some(caption) = t.caption.as_mut() {
            bake_stored_line_rows(&mut caption.blocks);
        }
        if !t.fixed_row_heights || t.cells.iter().all(|c| c.stored_line_extent.is_none()) {
            continue;
        }
        let mut rows: Vec<f64> = t.row_heights.iter().map(|&h| f64::from(h)).collect();
        // Claim 1 only (stored lines, capped): this writer does no layout, so a stale cell claims 0.
        t.grow_fixed_rows(&mut rows, hwp_model::document::CELL_PAD_DEFAULT, |_| 0.0);
        t.row_heights = rows.iter().map(|&h| h.ceil() as HwpUnit).collect();
    }
}

/// Forget the line records ([`Paragraph::line_records`]) of cells an op changed before the conversion — the text, or the
/// width it wraps at. Runs before every block is marked dirty, like [`bake_stored_line_rows`].
fn drop_stale_line_records(blocks: &mut [Block]) {
    fn walk(blocks: &mut [Block], stale: bool) {
        for b in blocks {
            match b {
                Block::Paragraph(p) if stale => p.line_records.clear(),
                Block::Paragraph(_) => {}
                Block::Table(t) => {
                    let reflowed = stale || t.widths_reflowed() || t.geometry_edited;
                    for c in &mut t.cells {
                        let stale = reflowed || c.any_dirty();
                        walk(&mut c.blocks, stale);
                    }
                }
            }
        }
    }
    walk(blocks, false);
}

/// The `<hp:linesegarray>` of a paragraph's line records.
fn line_records_xml(records: &[LineRecord]) -> String {
    let mut xml = String::from("<hp:linesegarray>");
    for l in records {
        xml.push_str(&format!(
            "<hp:lineseg textpos=\"{}\" vertpos=\"{}\" vertsize=\"{}\" textheight=\"{}\" baseline=\"{}\" spacing=\"{}\" horzpos=\"{}\" horzsize=\"{}\" flags=\"{}\"/>",
            l.text_pos,
            l.vert_pos,
            l.vert_size,
            l.text_height,
            l.baseline,
            l.spacing,
            l.horz_pos,
            l.horz_size,
            l.flags
        ));
    }
    xml.push_str("</hp:linesegarray>");
    xml
}

/// Project a table's ACTIVE cells to [`PlacedCell`]s, recursively projecting each cell's content.
fn placed_cells(t: &Table) -> Vec<PlacedCell> {
    t.cells
        .iter()
        .filter(|c| c.active)
        .map(|cell| PlacedCell {
            row: cell.row,
            col: cell.col,
            col_span: cell.col_span.max(1),
            row_span: cell.row_span.max(1),
            content: emit_blocks(&cell.blocks),
            bf_key: cell_bf_spec(cell).map(|s| bf_key(&s)),
            padding: cell.padding,
            // 이슈 074: 셀 실폭을 그대로 재방출한다 — 열 격자 합으로 바꿔 쓰면 행마다 열 경계가
            // 다른 표(ragged)에서 폭이 최대 2배까지 틀어지고, 재열기 시 셀 글이 더 줄바꿈돼
            // 무편집 왕복인데도 쪽수가 늘어난다.
            //
            // ⚠️ 단, 사용자가 열 너비를 편집했으면(`geometry_edited`) 실폭은 **낡은 값**이다 —
            // 그때는 `None` 을 내보내 열 격자(`col_widths`) 합으로 방출한다. 조판기도 같은 규칙을
            // 쓰므로(`place::cell_boxes`) 화면·저장 바이트가 어긋나지 않는다.
            width: (!t.geometry_edited).then_some(cell.width).flatten(),
            header: cell.header,
            attrs: cell.attrs.clone(),
        })
        .collect()
}

/// A paragraph's run sequence as ordered [`RunPiece`]s. Each run's text inlines collapse into one
/// `Text` piece (byte-identical to before). Inline markers (fields/notes, added in later phases)
/// flush the pending text and push a `Ctrl` piece in document order; Image/Equation are handled at
/// the block level (own paragraph) so they don't appear here.
fn para_runs(p: &Paragraph) -> Vec<RunPiece> {
    let has_marker = |r: &Run| {
        r.content.iter().any(|i| {
            matches!(
                i,
                Inline::FieldBegin(_)
                    | Inline::FieldEnd(_)
                    | Inline::Bookmark(_)
                    | Inline::Note(_)
                    | Inline::Equation(_)
                    | Inline::Image(_)
            )
        })
    };
    let mut out: Vec<RunPiece> = p
        .page_number_marks
        .iter()
        .map(|m| RunPiece::Ctrl(page_mark_xml(m)))
        .collect();
    for r in &p.runs {
        // Common case (no inline markers): collapse the run's text into one piece — byte-identical.
        if !has_marker(r) {
            let text: String = r
                .content
                .iter()
                .filter_map(|i| {
                    if let Inline::Text(t) = i {
                        Some(t.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            out.push(RunPiece::Text(text, r.char_shape));
            continue;
        }
        // Marker run: walk content in order, flushing text segments + emitting Ctrl markers.
        let mut text = String::new();
        let flush = |text: &mut String, out: &mut Vec<RunPiece>| {
            if !text.is_empty() {
                out.push(RunPiece::Text(std::mem::take(text), r.char_shape));
            }
        };
        for inl in &r.content {
            match inl {
                Inline::Text(t) => text.push_str(t),
                Inline::FieldBegin(m) => {
                    flush(&mut text, &mut out);
                    out.push(RunPiece::Ctrl(field_begin_xml(m)));
                }
                Inline::FieldEnd(id) => {
                    flush(&mut text, &mut out);
                    out.push(RunPiece::Ctrl(field_end_xml(*id)));
                }
                // A 수식 sitting INSIDE a run next to text (how OWPML — and now our HWPX parser —
                // carries it). Emitted in document order as its own `<hp:run>` so the text around it
                // survives; an equation-ONLY paragraph never reaches here (project_block's own arm).
                Inline::Equation(eq) => {
                    flush(&mut text, &mut out);
                    out.push(RunPiece::Equation(eq.clone()));
                }
                Inline::Image(im) => {
                    flush(&mut text, &mut out);
                    out.push(RunPiece::Image(im.clone()));
                }
                Inline::Bookmark(name) => {
                    flush(&mut text, &mut out);
                    out.push(RunPiece::Ctrl(format!(
                        "<hp:ctrl><hp:bookmark name=\"{}\"/></hp:ctrl>",
                        xml_escape(name)
                    )));
                }
                Inline::Note(nr) => {
                    flush(&mut text, &mut out);
                    out.push(RunPiece::Note {
                        kind: nr.kind,
                        number: nr.number,
                        prefix: nr.prefix_char,
                        suffix: nr.suffix_char,
                        inst: nr.inst_id,
                        body: emit_blocks(&nr.body),
                    });
                }
                _ => {}
            }
        }
        flush(&mut text, &mut out);
    }
    out
}

/// `<hp:fieldBegin>` for a field marker (wrapped in `<hp:ctrl>`). Minimal-but-valid: a single
/// `Command` string param (a hyperlink's URL). `id` doubles as `fieldid` so the matching `fieldEnd`
/// can reference it.
fn field_begin_xml(m: &hwp_model::document::FieldMarker) -> String {
    format!(
        "<hp:ctrl><hp:fieldBegin id=\"{id}\" type=\"{ftype}\" name=\"\" editable=\"1\" dirty=\"0\" zorder=\"0\" fieldid=\"{id}\" metaTag=\"\">\
<hp:parameters cnt=\"1\" name=\"\"><hp:stringParam name=\"Command\" xml:space=\"preserve\">{cmd}</hp:stringParam></hp:parameters>\
</hp:fieldBegin></hp:ctrl>",
        id = m.id,
        ftype = m.field_type,
        cmd = xml_escape(&m.command),
    )
}

/// `<hp:fieldEnd>` referencing the matching `fieldBegin` id.
fn field_end_xml(begin_id: u32) -> String {
    format!("<hp:ctrl><hp:fieldEnd beginIDRef=\"{begin_id}\" fieldid=\"{begin_id}\"/></hp:ctrl>")
}

/// Emit a sequence of cell blocks (paragraphs + nested tables, recursively) inside an open
/// `<hp:subList>`. `next_id` is a monotonic counter giving every `<hp:p>`/`<hp:tbl>` a unique id.
/// An empty cell gets one empty paragraph (a subList requires ≥1 `<hp:p>`).
fn emit_cell_content(out: &mut String, blocks: &[EmitBlock], ctx: &BodyCtx, next_id: &mut u64) {
    let base_para_ref = ctx.base_para_ref;
    if blocks.is_empty() {
        let pid = *next_id;
        *next_id += 1;
        out.push_str(&format!(
            "<hp:p id=\"{pid}\" paraPrIDRef=\"{base_para_ref}\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"0\"><hp:t></hp:t></hp:run></hp:p>"
        ));
        return;
    }
    for block in blocks {
        match block {
            EmitBlock::Para {
                para_shape,
                runs,
                page_break,
                lines,
                ..
            } => {
                let pid = *next_id;
                *next_id += 1;
                // The cell paragraph's REAL paraPr (synthesized), not the base ref — line spacing /
                // 문단간격 drive the cell's measured height (054 round-trip stability).
                let para_ref = (ctx.pref)(*para_shape);
                emit_paragraph(out, pid, &para_ref, "0", runs, *page_break, ctx, next_id);
                if !lines.is_empty() {
                    // After the runs, before the paragraph closes.
                    out.insert_str(out.len() - "</hp:p>".len(), &line_records_xml(lines));
                }
            }
            EmitBlock::Table(tbl) => {
                // A nested table lives inside a wrapping <hp:p><hp:run>…</hp:run></hp:p>.
                let pid = *next_id;
                let tid = *next_id + 1;
                *next_id += 2;
                let pb = if tbl.page_break { "1" } else { "0" };
                let holder_ref = tbl
                    .holder_para
                    .map(|i| (ctx.pref)(i))
                    .unwrap_or_else(|| base_para_ref.to_string());
                out.push_str(&format!(
                    "<hp:p id=\"{pid}\" paraPrIDRef=\"{holder_ref}\" styleIDRef=\"0\" pageBreak=\"{pb}\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"{}\">",
                    tbl.holder_char
                        .map_or_else(|| ctx.plain_ref.to_string(), ctx.cref)
                ));
                out.push_str(&tbl.holder_marks);
                emit_table(out, tid, tbl, ctx, next_id);
                out.push_str("<hp:t></hp:t></hp:run></hp:p>");
            }
            EmitBlock::Image {
                image,
                para_shape,
                char_shape,
            } => {
                let pid = *next_id;
                let picid = *next_id + 1;
                *next_id += 2;
                emit_pic(
                    out,
                    pid,
                    picid,
                    image,
                    &(ctx.pref)(*para_shape),
                    &(ctx.cref)(*char_shape),
                );
            }
            EmitBlock::Equation(eq) => {
                let pid = *next_id;
                let eqid = *next_id + 1;
                *next_id += 2;
                emit_equation(out, pid, eqid, eq, base_para_ref, ctx.plain_ref);
            }
        }
    }
}

/// Emit an embedded image as an inline (`treatAsChar`) `<hp:pic>` wrapped in its own `<hp:p>`. The
/// `<hc:img binaryItemIDRef="{bin_ref}">` links to the manifest `<opf:item id="{bin_ref}">` whose
/// href is the `BinData/{bin_ref}.{kind}` part. orgSz=curSz=display size with identity scale, so the
/// image renders at its stored display size; crop/wrap/anchor/rotation are v2.1+.
#[allow(clippy::too_many_arguments)]
fn emit_pic(
    out: &mut String,
    pid: u64,
    picid: u64,
    image: &ImageRef,
    base_para_ref: &str,
    plain_ref: &str,
) {
    out.push_str(&format!(
        "<hp:p id=\"{pid}\" paraPrIDRef=\"{base_para_ref}\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"{plain_ref}\">{}<hp:t></hp:t></hp:run></hp:p>",
        pic_xml(picid, image)
    ));
}

/// The bare `<hp:pic …>…</hp:pic>` element (no paragraph/run wrapper) — shared by the
/// own-paragraph emitter above and the INLINE run piece (a picture beside text, issue 82).
/// The `<hp:pic>` of a picture written from the model: its original markup at the model's size when it has one
/// (a moved picture, #697), else a plain one.
fn pic_xml(picid: u64, image: &ImageRef) -> String {
    let bin_ref = &image.bin_ref;
    let w = image.width.max(1);
    let h = image.height.max(1);
    if let Some(xml) = &image.source_xml {
        return resize_pic(xml, w, h).unwrap_or_else(|| xml.clone());
    }
    let (cx, cy) = (w / 2, h / 2);
    format!(
        "<hp:pic id=\"{picid}\" zOrder=\"0\" numberingType=\"PICTURE\" textWrap=\"TOP_AND_BOTTOM\" textFlow=\"BOTH_SIDES\" lock=\"0\" dropcapstyle=\"None\" href=\"\" groupLevel=\"0\" instid=\"{picid}\" reverse=\"0\">\
<hp:offset x=\"0\" y=\"0\"/><hp:orgSz width=\"{w}\" height=\"{h}\"/><hp:curSz width=\"{w}\" height=\"{h}\"/>\
<hp:flip horizontal=\"0\" vertical=\"0\"/><hp:rotationInfo angle=\"0\" centerX=\"{cx}\" centerY=\"{cy}\" rotateimage=\"1\"/>\
<hp:renderingInfo><hc:transMatrix e1=\"1\" e2=\"0\" e3=\"0\" e4=\"0\" e5=\"1\" e6=\"0\"/><hc:scaMatrix e1=\"1\" e2=\"0\" e3=\"0\" e4=\"0\" e5=\"1\" e6=\"0\"/><hc:rotMatrix e1=\"1\" e2=\"0\" e3=\"0\" e4=\"0\" e5=\"1\" e6=\"0\"/></hp:renderingInfo>\
<hc:img binaryItemIDRef=\"{bin_ref}\" bright=\"0\" contrast=\"0\" effect=\"REAL_PIC\" alpha=\"0\"/>\
<hp:imgRect><hc:pt0 x=\"0\" y=\"0\"/><hc:pt1 x=\"{w}\" y=\"0\"/><hc:pt2 x=\"{w}\" y=\"{h}\"/><hc:pt3 x=\"0\" y=\"{h}\"/></hp:imgRect>\
<hp:imgClip left=\"0\" right=\"{w}\" top=\"0\" bottom=\"{h}\"/><hp:inMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>\
<hp:imgDim dimwidth=\"{w}\" dimheight=\"{h}\"/><hp:effects/>\
<hp:sz width=\"{w}\" widthRelTo=\"ABSOLUTE\" height=\"{h}\" heightRelTo=\"ABSOLUTE\" protect=\"0\"/>\
<hp:pos treatAsChar=\"1\" affectLSpacing=\"0\" flowWithText=\"1\" allowOverlap=\"0\" holdAnchorAndSO=\"0\" vertRelTo=\"PARA\" horzRelTo=\"PARA\" vertAlign=\"TOP\" horzAlign=\"LEFT\" vertOffset=\"0\" horzOffset=\"0\"/>\
<hp:outMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/></hp:pic>"
    )
}

/// Emit a 수식 as an inline (`treatAsChar`) `<hp:equation>` wrapped in its own `<hp:p>`. The HWP
/// equation script is the SAME markup as OWPML's `<hp:script>`, so it round-trips verbatim (only
/// XML-escaped). Child order is sz→pos→outMargin→script (verified against a real Hancom equation);
/// empty font/version fall back to Hancom's defaults.
fn emit_equation(
    out: &mut String,
    pid: u64,
    eqid: u64,
    eq: &EquationRef,
    base_para_ref: &str,
    plain_ref: &str,
) {
    out.push_str(&format!(
        "<hp:p id=\"{pid}\" paraPrIDRef=\"{base_para_ref}\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"{plain_ref}\">{}<hp:t></hp:t></hp:run></hp:p>",
        equation_xml(eqid, eq)
    ));
}

/// The bare `<hp:equation …>…</hp:equation>` element (no paragraph/run wrapper) — shared by the
/// own-paragraph emitter above and the INLINE run piece (a 수식 beside text, the HWPX shape).
fn equation_xml(eqid: u64, eq: &EquationRef) -> String {
    let w = eq.width.max(1);
    let h = eq.height.max(1);
    let font = if eq.font.is_empty() {
        "HYhwpEQ"
    } else {
        eq.font.as_str()
    };
    let version = if eq.version.is_empty() {
        "Equation Version 60"
    } else {
        eq.version.as_str()
    };
    let base_unit = if eq.base_unit == 0 {
        1000
    } else {
        eq.base_unit
    };
    let baseline = eq.baseline;
    let color = eq.color.to_hex();
    let script = xml_escape(&eq.script);
    let treat_as_char = usize::from(eq.treat_as_char);
    format!(
        "<hp:equation id=\"{eqid}\" zOrder=\"0\" numberingType=\"EQUATION\" textWrap=\"TOP_AND_BOTTOM\" textFlow=\"BOTH_SIDES\" lock=\"0\" dropcapstyle=\"None\" version=\"{version}\" baseLine=\"{baseline}\" textColor=\"{color}\" baseUnit=\"{base_unit}\" lineMode=\"CHAR\" font=\"{font}\">\
<hp:sz width=\"{w}\" widthRelTo=\"ABSOLUTE\" height=\"{h}\" heightRelTo=\"ABSOLUTE\" protect=\"0\"/>\
<hp:pos treatAsChar=\"{treat_as_char}\" affectLSpacing=\"0\" flowWithText=\"1\" allowOverlap=\"0\" holdAnchorAndSO=\"0\" vertRelTo=\"PARA\" horzRelTo=\"PARA\" vertAlign=\"TOP\" horzAlign=\"LEFT\" vertOffset=\"0\" horzOffset=\"0\"/>\
<hp:outMargin left=\"56\" right=\"56\" top=\"0\" bottom=\"0\"/>\
<hp:script>{script}</hp:script></hp:equation>"
    )
}

/// The recurring emit context threaded through paragraph/cell/note-body emission: how to resolve a
/// run's char_shape index → charPrIDRef, plus the default refs a note body needs to recurse.
struct BodyCtx<'a> {
    cref: &'a dyn Fn(usize) -> String,
    /// Resolve a paragraph's `para_shape` index → `paraPrIDRef` (synthesized id, else the base ref).
    /// Load-bearing for CELL paragraphs (054): they used to hardcode the base ref, dropping the
    /// cell text's real line-spacing/문단간격 → reopened tables measured taller → page drift.
    pref: &'a dyn Fn(usize) -> String,
    base_para_ref: &'a str,
    plain_ref: &'a str,
    bf: &'a str,
    bf_ref: &'a BTreeMap<String, String>,
    /// [`SynthPlan::wide_blank_is_element`].
    wide_blank_is_element: bool,
}

/// Emit one `<hp:p>` from its [`RunPiece`] sequence: Text pieces resolve their char_shape via
/// `ctx.cref` → `<hp:run><hp:t>`; Ctrl pieces emit verbatim run-body XML; Note pieces emit the
/// foot/endnote ctrl with its body recursed through `emit_cell_content` (SEAM B). An empty piece
/// list emits one empty run. (linesegarray omitted — Hancom recomputes layout on open.)
#[allow(clippy::too_many_arguments)]
fn emit_paragraph(
    out: &mut String,
    id: u64,
    para_ref: &str,
    style_ref: &str,
    pieces: &[RunPiece],
    page_break: bool,
    ctx: &BodyCtx,
    next_id: &mut u64,
) {
    let pb = if page_break { "1" } else { "0" };
    out.push_str(&format!(
        "<hp:p id=\"{id}\" paraPrIDRef=\"{para_ref}\" styleIDRef=\"{style_ref}\" pageBreak=\"{pb}\" columnBreak=\"0\" merged=\"0\">"
    ));
    if pieces.is_empty() {
        out.push_str("<hp:run charPrIDRef=\"0\"><hp:t></hp:t></hp:run>");
    }
    for piece in pieces {
        match piece {
            RunPiece::Text(text, idx) => out.push_str(&format!(
                "<hp:run charPrIDRef=\"{}\"><hp:t>{}</hp:t></hp:run>",
                (ctx.cref)(*idx),
                TextWriter::fresh(ctx.wide_blank_is_element).xml(text)
            )),
            RunPiece::Ctrl(xml) => {
                out.push_str(&format!("<hp:run charPrIDRef=\"0\">{xml}</hp:run>"));
            }
            RunPiece::Equation(eq) => {
                let eqid = *next_id;
                *next_id += 1;
                out.push_str(&format!(
                    "<hp:run charPrIDRef=\"{}\">{}<hp:t></hp:t></hp:run>",
                    ctx.plain_ref,
                    equation_xml(eqid, eq)
                ));
            }
            RunPiece::Image(im) => {
                let picid = *next_id;
                *next_id += 1;
                out.push_str(&format!(
                    "<hp:run charPrIDRef=\"{}\">{}<hp:t></hp:t></hp:run>",
                    ctx.plain_ref,
                    pic_xml(picid, im)
                ));
            }
            RunPiece::Table(table) => {
                let tid = *next_id;
                *next_id += 1;
                out.push_str(&format!(
                    "<hp:run charPrIDRef=\"{}\">",
                    table
                        .holder_char
                        .map_or_else(|| ctx.plain_ref.to_string(), ctx.cref)
                ));
                emit_table(out, tid, table, ctx, next_id);
                out.push_str("<hp:t></hp:t></hp:run>");
            }
            RunPiece::Note {
                kind,
                number,
                prefix,
                suffix,
                inst,
                body,
            } => {
                let tag = match kind {
                    NoteKind::Foot => "footNote",
                    NoteKind::End => "endNote",
                };
                out.push_str(&format!(
                    "<hp:run charPrIDRef=\"0\"><hp:ctrl><hp:{tag} number=\"{number}\" prefixChar=\"{prefix}\" suffixChar=\"{suffix}\" instId=\"{inst}\">\
<hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"TOP\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">"
                ));
                emit_cell_content(out, body, ctx, next_id);
                out.push_str(&format!("</hp:subList></hp:{tag}></hp:ctrl></hp:run>"));
            }
        }
    }
    out.push_str("</hp:p>");
}

/// Emit a native `<hp:tbl>` honoring cell merge (colSpan/rowSpan) + per-cell borders/shade. Covered
/// positions are omitted and fully-covered `<hp:tr>` are suppressed (Hancom's convention).
/// Geometry uses the CAPTURED real values when present (issue 054, F2 — col widths, per-row stored
/// heights, in/out margins, outline borderFill); otherwise the legacy synthetic constants, so an
/// editor-inserted table (nothing captured) emits byte-identically to pre-F2. Hancom re-lays-out
/// on open either way — but OUR re-open (rhwp parse → lift) reads these values back as the
/// row-height floors / paddings that keep pagination stable (the 8p→6p 왕복 증상).
fn emit_table(out: &mut String, tid: u64, t: &EmitTable, ctx: &BodyCtx, next_id: &mut u64) {
    let (bf, bf_ref) = (ctx.bf, ctx.bf_ref);
    const W_DEFAULT: u64 = 42520; // standard A4 text width in HWPUNIT (fallback when widths unknown)
    const RH: u64 = hwp_model::document::NEW_TABLE_ROW_HEIGHT as u64; // when stored heights are unknown
    let (rows, cols) = (t.rows, t.cols);
    // Use the CAPTURED per-column widths when they're present and valid (one positive entry per
    // column) — this preserves a .hwp table's real proportions (e.g. a narrow label column + wide
    // value column). Otherwise fall back to uniform columns summing to the standard text width.
    let widths_ok = t.col_widths.len() == cols && t.col_widths.iter().all(|&w| w > 0);
    let widths: Vec<u64> = if widths_ok {
        t.col_widths.iter().map(|&w| w as u64).collect()
    } else {
        let cw = W_DEFAULT / cols as u64;
        (0..cols)
            .map(|c| {
                if c + 1 == cols {
                    W_DEFAULT - cw * (cols as u64 - 1)
                } else {
                    cw
                }
            })
            .collect()
    };
    let w_total: u64 = widths.iter().sum();
    let span_w = |c: usize, n: usize| widths[c..(c + n).min(cols)].iter().sum::<u64>();
    // Per-row STORED heights (F2): emitted verbatim into <hp:cellSz> so a re-open lifts back the
    // SAME row-height floors (020) the original .hwp carried. A 0 slot stays 0 = content-sized/auto
    // (never inflated to RH — that's what repaginated re-opened docs). Malformed/absent vec → the
    // legacy uniform RH per row (editor-inserted tables; byte-stable with pre-F2).
    let heights_ok = t.row_heights.len() == rows && t.row_heights.iter().any(|&h| h > 0);
    let rh_of = |r: usize| -> u64 {
        if heights_ok {
            t.row_heights[r].max(0) as u64
        } else {
            RH
        }
    };
    // A ROW-SPANNING cell's <hp:cellSz height> = 덮는 행 높이의 **합**. 이게 왕복 항등원이다:
    // 재열기 때 `stored_row_heights` 는 ① 한 행짜리 셀로 각 행을 정하고 ② 병합 셀은 덮는 행 합이
    // 모자랄 때만 부족분을 더하므로(이슈 074), 합을 그대로 쓰면 부족분이 0 이라 어떤 행도 부풀지
    // 않는다. (예전엔 lift 가 height/span 을 모든 행에 균등 분배해서 합을 쓰면 짧은 행이 부풀었고,
    // 그래서 `span × min(행높이)` 라는 우회를 썼다 — 그 균등 분배 자체가 과다 예약의 원인이었다.)
    let span_h = |r: usize, n: usize| -> u64 {
        let end = (r + n).min(rows);
        if end <= r {
            return rh_of(r);
        }
        (r..end).map(rh_of).sum()
    };
    let height = (0..rows).map(rh_of).sum::<u64>();
    let w = w_total; // table box width = sum of column widths
                     // Outer margins: unknown (editor tables) → the legacy 283 box. See `emit_outer_margin`.
    let [oml, omr, omt, omb] = t.outer_margin.map_or([283; 4], |m| m.map(|v| v.max(0)));
    let [iml, imr, imt, imb] = t.padding.unwrap_or(hwp_model::document::NEW_TABLE_PADDING);
    // Table OUTLINE borderFill (표 외곽): the synthesized faithful entry, else the reused document bf.
    // 이슈 247: 저장 높이가 정확값이면 HWPX 에도 그렇게 적는다(자동 맞춤 안 함).
    let no_adjust = u8::from(t.fixed_row_heights);
    let repeat = u8::from(!t.header_off);
    let tac = u8::from(t.treat_as_char);
    let tpb = t.tbl_page_break;
    // #467: a floating table keeps its wrap, z-order and anchor offsets; everything else stays the
    // legacy inline placement (byte-stable with earlier output).
    let (wrap, z, vrel, hrel, valign, halign, voff, hoff) = match &t.float {
        Some(f) => (
            f.text_wrap.as_str(),
            f.z_order,
            f.vert_rel_to.as_str(),
            f.horz_rel_to.as_str(),
            f.vert_align.as_str(),
            f.horz_align.as_str(),
            f.vert_offset,
            f.horz_offset,
        ),
        None => ("TOP_AND_BOTTOM", 0, "PARA", "COLUMN", "TOP", "LEFT", 0, 0),
    };
    let tbl_bf = t
        .bf_key
        .as_deref()
        .and_then(|k| bf_ref.get(k))
        .map(String::as_str)
        .unwrap_or(bf);
    out.push_str(&format!(
        "<hp:tbl id=\"{tid}\" zOrder=\"{z}\" numberingType=\"TABLE\" textWrap=\"{wrap}\" textFlow=\"BOTH_SIDES\" lock=\"0\" dropcapstyle=\"None\" pageBreak=\"{tpb}\" repeatHeader=\"{repeat}\" rowCnt=\"{rows}\" colCnt=\"{cols}\" cellSpacing=\"0\" borderFillIDRef=\"{tbl_bf}\" noAdjust=\"{no_adjust}\">\
<hp:sz width=\"{w}\" widthRelTo=\"ABSOLUTE\" height=\"{height}\" heightRelTo=\"ABSOLUTE\" protect=\"0\"/>\
<hp:pos treatAsChar=\"{tac}\" affectLSpacing=\"0\" flowWithText=\"1\" allowOverlap=\"0\" holdAnchorAndSO=\"0\" vertRelTo=\"{vrel}\" horzRelTo=\"{hrel}\" vertAlign=\"{valign}\" horzAlign=\"{halign}\" vertOffset=\"{voff}\" horzOffset=\"{hoff}\"/>\
<hp:outMargin left=\"{oml}\" right=\"{omr}\" top=\"{omt}\" bottom=\"{omb}\"/>"
    ));
    // #543 — 캡션은 OWPML 순서대로 바깥 여백 다음 · 안 여백 앞(sz → pos → outMargin → caption → inMargin → tr).
    if let Some(caption) = &t.caption {
        out.push_str(&format!(
            "<hp:caption side=\"{}\" fullSz=\"{}\" width=\"{}\" gap=\"{}\" lastWidth=\"{}\">\
<hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"TOP\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">",
            caption.side,
            u8::from(caption.full_sz),
            caption.width,
            caption.gap,
            caption.last_width
        ));
        emit_cell_content(out, &caption.content, ctx, next_id);
        out.push_str("</hp:subList></hp:caption>");
    }
    out.push_str(&format!(
        "<hp:inMargin left=\"{iml}\" right=\"{imr}\" top=\"{imt}\" bottom=\"{imb}\"/>"
    ));
    for r in 0..rows {
        // Origin cells whose top-left lies in this row, left to right.
        let mut row_cells: Vec<&PlacedCell> = t.cells.iter().filter(|c| c.row == r).collect();
        row_cells.sort_by_key(|c| c.col);
        if row_cells.is_empty() {
            continue; // fully covered by row-spans from above — suppress the <hp:tr>
        }
        out.push_str("<hp:tr>");
        for cell in row_cells {
            let cellbf = cell
                .bf_key
                .as_ref()
                .and_then(|k| bf_ref.get(k))
                .map(String::as_str)
                .unwrap_or(bf);
            let header = if t.title_cells_known {
                if cell.header {
                    "1"
                } else {
                    "0"
                }
            } else if r == 0 && !t.header_off {
                "1"
            } else {
                "0"
            };
            // Cell padding: its OWN margins when declared (hasMargin="1"), else the table default.
            let has_margin = if cell.padding.is_some() { "1" } else { "0" };
            let [cml, cmr, cmt, cmb] = cell.padding.unwrap_or([iml, imr, imt, imb]);
            let attrs = cell.attrs.as_deref().cloned().unwrap_or_default();
            let (name, protect, editable) = (
                xml_escape(&attrs.name).replace('"', "&quot;"),
                u8::from(attrs.protect),
                u8::from(attrs.editable),
            );
            let (direction, wrap, align) =
                (attrs.text_direction, attrs.line_wrap, attrs.vert_align);
            out.push_str(&format!(
                "<hp:tc name=\"{name}\" header=\"{header}\" hasMargin=\"{has_margin}\" protect=\"{protect}\" editable=\"{editable}\" dirty=\"0\" borderFillIDRef=\"{cellbf}\">\
<hp:subList id=\"\" textDirection=\"{direction}\" lineWrap=\"{wrap}\" vertAlign=\"{align}\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">"
            ));
            // The cell's full content — paragraphs AND nested tables, recursively.
            emit_cell_content(out, &cell.content, ctx, next_id);
            out.push_str(&format!(
                "</hp:subList>\
<hp:cellAddr colAddr=\"{}\" rowAddr=\"{r}\"/>\
<hp:cellSpan colSpan=\"{}\" rowSpan=\"{}\"/>\
<hp:cellSz width=\"{}\" height=\"{}\"/>\
<hp:cellMargin left=\"{cml}\" right=\"{cmr}\" top=\"{cmt}\" bottom=\"{cmb}\"/></hp:tc>",
                cell.col,
                cell.col_span,
                cell.row_span,
                cell.width
                    .filter(|&w| w > 0)
                    .map(|w| w as u64)
                    .unwrap_or_else(|| span_w(cell.col, cell.col_span)),
                span_h(cell.row, cell.row_span),
            ));
        }
        out.push_str("</hp:tr>");
    }
    out.push_str("</hp:tbl>");
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The borderFill of the document's first existing table (known-good for tables), or `None` when the
/// document has no table — then [`build_synth_plan`] synthesizes a default one (A-6).
fn find_table_borderfill(pkg: &Package) -> Option<String> {
    for name in pkg.section_part_names() {
        if let Ok(bytes) = pkg.read_part(&name) {
            let s = String::from_utf8_lossy(&bytes);
            if let Some(p) = s.find("<hp:tbl") {
                if let Some(v) = first_attr(&s[p..], "borderFillIDRef") {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Last resort when neither a table nor a synthesized default exists (a header WITHOUT a
/// `<hh:borderFills>` pool): the highest borderFill id, else `None` (the emitter then uses "1").
fn header_borderfill_fallback(pkg: &Package) -> Option<String> {
    let hdr = pkg.read_header()?;
    let s = String::from_utf8_lossy(&hdr);
    max_numeric_attr(&s, "borderFill id=\"")
}

/// Value of the FIRST occurrence of `name="…"` in the slice.
fn first_attr<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let start = s.find(&pat)? + pat.len();
    let rest = &s[start..];
    rest.find('"').map(|end| &rest[..end])
}

/// Largest numeric value across all `{pat}N"` occurrences (e.g. the top borderFill id).
fn max_numeric_attr(s: &str, pat: &str) -> Option<String> {
    let mut best: Option<u64> = None;
    let mut idx = 0;
    while let Some(p) = s[idx..].find(pat) {
        let start = idx + p + pat.len();
        let rest = &s[start..];
        match rest.find('"') {
            Some(end) => {
                if let Ok(v) = rest[..end].parse::<u64>() {
                    best = Some(best.map_or(v, |b| b.max(v)));
                }
                idx = start + end;
            }
            None => break,
        }
    }
    best.map(|v| v.to_string())
}

/// Value of the LAST occurrence of `name="…"` in the XML (reuse an existing valid ref).
fn last_attr<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let start = s.rfind(&pat)? + pat.len();
    let rest = &s[start..];
    rest.find('"').map(|end| &rest[..end])
}

/// Largest numeric `id="…"` in the XML (new ids start above this to avoid collisions).
fn max_id(s: &str) -> u64 {
    let pat = "id=\"";
    let mut max = 0u64;
    let mut idx = 0;
    while let Some(p) = s[idx..].find(pat) {
        let start = idx + p + pat.len();
        let rest = &s[start..];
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

#[cfg(test)]
mod tests {
    use super::*;

    /// #537 — the conversion bakes the same rows the typesetter grows: stored lines + padding, capped at
    /// Hangul's stored object height for a 글자처럼 취급 table (the cut shared by growth — an assumption).
    /// A table with a content-sized row (height 0) is not capped — the writer cannot size that row, so
    /// the typesetter does not cap it either. An edited cell is not baked; other rows still are. Tables
    /// in cells and in captions are baked too.
    #[test]
    fn baking_grows_rows_up_to_the_stored_object_height() {
        let cell = |row: usize, extent: HwpUnit| Cell {
            row,
            col: 0,
            stored_line_extent: Some(extent),
            ..Default::default()
        };
        let table = |cap: Option<HwpUnit>, heights: Vec<HwpUnit>| Table {
            rows: 2,
            cols: 1,
            cells: vec![cell(0, 3_000), cell(1, 2_000)],
            col_widths: vec![10_000],
            row_heights: heights,
            fixed_row_heights: true,
            padding: Some([0, 0, 0, 0]),
            stored_object_height: cap,
            ..Default::default()
        };
        let baked = |t: Table| {
            let mut blocks = vec![Block::Table(t)];
            bake_stored_line_rows(&mut blocks);
            let Block::Table(t) = blocks.remove(0) else {
                unreachable!()
            };
            t
        };
        for (cap, heights, want) in [
            (None, vec![1_000, 1_000], vec![3_000, 2_000]),
            (Some(3_500), vec![1_000, 1_000], vec![2_000, 1_500]),
            (Some(2_000), vec![1_000, 1_000], vec![1_000, 1_000]),
            // a content-sized row (0) → no cap; the 0 row is left alone
            (Some(2_000), vec![1_000, 0], vec![3_000, 0]),
        ] {
            assert_eq!(
                baked(table(cap, heights.clone())).row_heights,
                want,
                "{cap:?} {heights:?}"
            );
        }
        // an edited cell's stored lines are stale (its need is a laid-out height): not baked
        let mut edited = table(None, vec![1_000, 1_000]);
        edited.cells[0].dirty.mark();
        assert_eq!(baked(edited).row_heights, vec![1_000, 2_000]);
        // a table in a cell and a table in a caption are baked
        let mut outer = table(None, vec![9_000, 9_000]);
        outer.cells[0].blocks = vec![Block::Table(table(None, vec![1_000, 1_000]))];
        outer.caption = Some(TableCaption {
            blocks: vec![Block::Table(table(None, vec![1_000, 1_000]))],
            ..Default::default()
        });
        let outer = baked(outer);
        let Block::Table(in_cell) = &outer.cells[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(in_cell.row_heights, vec![3_000, 2_000], "table in a cell");
        let Block::Table(in_caption) = &outer.caption.as_ref().unwrap().blocks[0] else {
            unreachable!()
        };
        assert_eq!(
            in_caption.row_heights,
            vec![3_000, 2_000],
            "table in a caption"
        );
    }
    use crate::parse::parse_semantic;

    fn sample() -> Vec<u8> {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/sample.hwpx");
        std::fs::read(p).expect("read corpus/sample.hwpx")
    }

    /// A real Hancom-produced HWPX (full header.xml pools) — needed to exercise synthesis.
    fn showcase() -> Vec<u8> {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpx/FormattingShowcase.hwpx"
        );
        std::fs::read(p).expect("read corpus/hwpx/FormattingShowcase.hwpx")
    }

    fn eq_ref(script: &str) -> EquationRef {
        EquationRef {
            script: script.into(),
            font: String::new(),
            base_unit: 1000,
            baseline: 85,
            color: Color::from_hex("#000000").unwrap(),
            width: 3000,
            height: 1500,
            treat_as_char: true,
            version: String::new(),
            rendered_svg: None,
        }
    }

    fn para_with(content: Vec<Inline>) -> Block {
        Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content,
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    /// .hwp lift 의 수식은 **자기 문단 하나**(object_paragraph)라 `EmitBlock::Equation` 으로 나간다 —
    /// 예전 그대로. 반면 HWPX 는 수식이 런 안에서 텍스트 **옆에** 산다: 그 문단까지 Equation 으로
    /// 뭉개면 텍스트가 조용히 사라진다("사용자 콘텐츠 삭제 금지"). 두 모양을 모두 잠근다.
    #[test]
    fn equation_only_paragraph_emits_as_object_mixed_one_keeps_its_text() {
        // (a) 수식만 있는 문단 → 전용 오브젝트 문단(.hwp 경로, 바이트동일 유지).
        let only = para_with(vec![Inline::Equation(eq_ref("1 over 2"))]);
        assert!(matches!(project_block(&only), EmitBlock::Equation(_)));

        // (b) 텍스트 + 수식 섞인 문단(HWPX 모양) → 일반 문단 + 인라인 수식 조각.
        let mixed = para_with(vec![
            Inline::Text("앞".into()),
            Inline::Equation(eq_ref("a over b")),
            Inline::Text("뒤".into()),
        ]);
        let EmitBlock::Para { runs, .. } = project_block(&mixed) else {
            panic!("섞인 문단은 Para 로 나가야 한다");
        };
        let texts: String = runs
            .iter()
            .filter_map(|p| match p {
                RunPiece::Text(t, _) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, "앞뒤", "수식 옆 텍스트가 살아 있어야 한다");
        assert_eq!(
            runs.iter()
                .filter(|p| matches!(p, RunPiece::Equation(_)))
                .count(),
            1,
            "수식도 인라인 조각으로 함께 나가야 한다"
        );
    }

    fn img_ref() -> ImageRef {
        ImageRef {
            bin_ref: "image1".into(),
            width: 4000,
            height: 3000,
            ..Default::default()
        }
    }

    /// Issue 82: a picture riding on a text host must not become EmitBlock::Image (that drops
    /// the text). Image-only paragraphs keep the dedicated object path.
    #[test]
    fn image_only_paragraph_emits_as_object_mixed_one_keeps_its_text() {
        let only = para_with(vec![Inline::Image(img_ref())]);
        assert!(matches!(project_block(&only), EmitBlock::Image { .. }));

        let placeholder = para_with(vec![
            Inline::Text("\u{FFFC}".into()),
            Inline::Image(img_ref()),
        ]);
        assert!(
            matches!(project_block(&placeholder), EmitBlock::Image { .. }),
            "U+FFFC 자리표시만 있는 호스트는 그림 전용 문단으로 나간다"
        );

        let mixed = para_with(vec![Inline::Text("본문".into()), Inline::Image(img_ref())]);
        let EmitBlock::Para { runs, .. } = project_block(&mixed) else {
            panic!("텍스트+그림 호스트는 Para 로 나가야 한다");
        };
        let texts: String = runs
            .iter()
            .filter_map(|p| match p {
                RunPiece::Text(t, _) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, "본문", "그림 옆 텍스트가 살아 있어야 한다");
        assert_eq!(
            runs.iter()
                .filter(|p| matches!(p, RunPiece::Image(_)))
                .count(),
            1,
            "그림도 인라인 조각으로 함께 나가야 한다"
        );
    }

    /// 섞인 문단이 실제 XML 로 나갈 때 텍스트와 `<hp:equation>` 이 **둘 다** 있어야 한다
    /// (표 구조 변경 시 셀 본문이 IR 에서 통째로 재작성되는 경로의 회귀 잠금).
    #[test]
    fn mixed_equation_paragraph_emits_both_text_and_equation_xml() {
        let cref = |_: usize| "0".to_string();
        let pref = |_: usize| "0".to_string();
        let ctx = BodyCtx {
            cref: &cref,
            pref: &pref,
            base_para_ref: "0",
            plain_ref: "0",
            bf: "1",
            bf_ref: &BTreeMap::new(),
            wide_blank_is_element: false,
        };
        let mixed = para_with(vec![
            Inline::Text("앞".into()),
            Inline::Equation(eq_ref("x^2")),
        ]);
        let mut out = String::new();
        let mut next_id = 100u64;
        emit_cell_content(&mut out, &[project_block(&mixed)], &ctx, &mut next_id);
        assert!(out.contains("앞"), "텍스트 유실: {out}");
        assert!(out.contains("<hp:equation "), "수식 유실: {out}");
        assert!(
            out.contains("<hp:script>x^2</hp:script>"),
            "스크립트: {out}"
        );
    }

    #[test]
    fn synthesizes_charpr_for_formatted_run() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        // A red, bold CharShape interned at index 0; a default run won't synthesize.
        let red_bold = CharShape {
            bold: true,
            text_color: Color::from_hex("#FF0000").unwrap(),
            ..Default::default()
        };
        doc.char_shapes.push(red_bold);
        let red_idx = doc.char_shapes.len() - 1;
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: red_idx,
                content: vec![Inline::Text("합성된 글자".into())],
                ..Default::default()
            }],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        // header.xml must gain a synthesized charPr (red + bold), with itemCnt bumped and the
        // charProperties container still balanced (the container-vs-element regression).
        let pkg = Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        assert_eq!(
            header.matches("<hh:charProperties").count(),
            1,
            "container not duplicated"
        );
        assert_eq!(
            header.matches("</hh:charProperties>").count(),
            1,
            "container balanced"
        );
        assert!(
            header.contains("<hh:bold/>"),
            "a bold charPr was synthesized"
        );
        assert!(
            header.contains(r##"textColor="#FF0000""##),
            "red charPr synthesized"
        );
        // round-trips + opens safely
        let doc2 = parse_semantic(&out).unwrap();
        assert!(doc2.plain_text().contains("합성된 글자"));
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    /// 054 F2: a table carrying CAPTURED real geometry (row heights / paddings / outer margins /
    /// per-edge borders) emits those actual values — no more RH·510/141·283 hardcodes — and the
    /// bordered cell references a SYNTHESIZED faithful borderFill, not the reused table bf.
    #[test]
    fn table_emits_captured_real_geometry_and_borders() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let red = Color::from_hex("#FF0000").unwrap();
        let mk = |row: usize, text: &str| Cell {
            row,
            col: 0,
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                dirty: Dirty(true),
                ..Default::default()
            })],
            dirty: Dirty(true),
            ..Default::default()
        };
        let mut c0 = mk(0, "위");
        c0.padding = Some([100, 200, 50, 60]); // 셀 고유 여백 → hasMargin="1"
        c0.borders = [
            Some(CellEdge {
                color: red,
                style: LineStyle::Solid,
                width_px: 1.0,
            }), // left: 0.25mm red
            None,
            None,
            Some(CellEdge {
                color: Color {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                style: LineStyle::None,
                width_px: 0.5,
            }), // bottom: 선없음
        ];
        let c1 = mk(1, "아래");
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Table(Table {
            rows: 2,
            cols: 1,
            cells: vec![c0, c1],
            col_widths: vec![8000],
            row_heights: vec![1500, 3000], // 저장 행높이 실값 (020 floor의 재방출 소스)
            padding: Some([400, 401, 402, 403]), // 표 기본 안쪽 여백 (inMargin)
            outer_margin_left: 10,
            outer_margin_right: 20,
            outer_margin_top: 30,
            outer_margin_bottom: 40,
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        // 실값 방출 (하드코딩 제거 증빙)
        assert!(
            sec0.contains(r#"<hp:inMargin left="400" right="401" top="402" bottom="403"/>"#),
            "표 안쪽 여백 실값"
        );
        assert!(
            sec0.contains(r#"<hp:outMargin left="10" right="20" top="30" bottom="40"/>"#),
            "표 바깥 여백 실값"
        );
        assert!(
            sec0.contains(r#"<hp:cellSz width="8000" height="1500"/>"#),
            "행0 저장 높이"
        );
        assert!(
            sec0.contains(r#"<hp:cellSz width="8000" height="3000"/>"#),
            "행1 저장 높이"
        );
        assert!(sec0.contains(r#"height="4500""#), "표 전체 높이 = Σ행높이");
        assert!(
            sec0.contains(r#"hasMargin="1""#)
                && sec0.contains(r#"<hp:cellMargin left="100" right="200" top="50" bottom="60"/>"#),
            "셀 고유 여백 실값"
        );
        // 헤더에 충실한 borderFill 합성 (좌: SOLID 0.25mm 빨강, 하: 선없음)
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        assert!(
            header.contains(r##"<hh:leftBorder type="SOLID" width="0.25 mm" color="#FF0000"/>"##),
            "좌 테두리 실값 합성: {header}"
        );
        assert!(
            header.contains(r#"<hh:bottomBorder type="NONE""#),
            "하 테두리 선없음 합성"
        );
        assert_eq!(
            header.matches("<hh:borderFills").count(),
            1,
            "container balanced"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    /// 표 캡션(과 머리말 · 꼬리말 · 각주가 같은 `emit_blocks` 를 지난다) 안의 뺀 표 앵커도 모양을 감싸는 문단에 넘긴다.
    #[test]
    fn a_dropped_anchor_inside_a_caption_lends_its_paragraph_shape() {
        let inner = |shape: usize| {
            vec![
                Block::Paragraph(Paragraph {
                    para_shape: shape,
                    is_table_anchor: true,
                    provenance: Provenance {
                        source: Some(SourceFormat::Hwp5),
                        raw: None,
                    },
                    ..Default::default()
                }),
                Block::Table(Table {
                    rows: 1,
                    cols: 1,
                    ..Default::default()
                }),
            ]
        };
        let outer = Block::Table(Table {
            rows: 1,
            cols: 1,
            caption: Some(TableCaption {
                position: TableCaptionPosition::Bottom,
                blocks: inner(6),
                spacing: 0,
                width: 0,
                max_width: 0,
                include_margin: false,
            }),
            ..Default::default()
        });
        let EmitBlock::Table(t) = project_block(&outer) else {
            panic!("table")
        };
        let holders: Vec<Option<usize>> = t
            .caption
            .expect("caption")
            .content
            .into_iter()
            .filter_map(|b| match b {
                EmitBlock::Table(t) => Some(t.holder_para),
                _ => None,
            })
            .collect();
        assert_eq!(holders, vec![Some(6)]);
    }

    /// 뺀 표 앵커 문단의 모양이 그 표들을 감싸는 문단 모양이 된다 — .hwp 순서(앵커가 앞)와 HWPX 순서(앵커가 뒤) 모두.
    /// 글 문단이 끼면 앞 앵커는 끊기고, 이미 감싸는 모양을 가진 표(넣은 표)는 제 것을 지킨다.
    #[test]
    fn a_dropped_table_anchor_lends_its_paragraph_shape_to_the_table_wrappers() {
        let anchor = |shape: usize, source: SourceFormat| {
            Block::Paragraph(Paragraph {
                para_shape: shape,
                is_table_anchor: true,
                provenance: Provenance {
                    source: Some(source),
                    raw: None,
                },
                ..Default::default()
            })
        };
        let text = || {
            Block::Paragraph(Paragraph {
                para_shape: 9,
                runs: vec![Run {
                    content: vec![Inline::Text("글".into())],
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let table = |own: Option<usize>| {
            Block::Table(Table {
                rows: 1,
                cols: 1,
                holder_para_shape: own,
                ..Default::default()
            })
        };
        let holders = |blocks: &[Block]| -> Vec<Option<usize>> {
            emit_blocks(blocks)
                .into_iter()
                .filter_map(|b| match b {
                    EmitBlock::Table(t) => Some(t.holder_para),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            holders(&[
                anchor(3, SourceFormat::Hwp5),
                table(None),
                table(None),
                text(),
                table(None),
                anchor(5, SourceFormat::Hwp5),
                table(Some(8)),
            ]),
            vec![Some(3), Some(3), None, Some(8)],
            ".hwp 순서"
        );
        assert_eq!(
            holders(&[
                table(None),
                table(None),
                anchor(7, SourceFormat::Hwpx),
                table(None),
                text(),
            ]),
            vec![Some(7), Some(7), None],
            "HWPX 순서"
        );
        // 글자 모양도 앵커의 것 — 한컴이 그 크기로 표 아래 간격을 정한다.
        let sized = |shape: usize, char_shape: usize| {
            let Block::Paragraph(mut p) = anchor(shape, SourceFormat::Hwp5) else {
                unreachable!()
            };
            p.runs = vec![Run {
                char_shape,
                ..Default::default()
            }];
            Block::Paragraph(p)
        };
        let chars: Vec<Option<usize>> = emit_blocks(&[
            sized(3, 21),
            table(None),
            text(),
            table(None),
            sized(5, 22),
            table(Some(8)),
        ])
        .into_iter()
        .filter_map(|b| match b {
            EmitBlock::Table(t) => Some(t.holder_char),
            _ => None,
        })
        .collect();
        assert_eq!(chars, vec![Some(21), None, None]);
        // 칸 안 표도 같은 함수를 지난다.
        let cell_table = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: vec![anchor(4, SourceFormat::Hwp5), table(None)],
                ..Default::default()
            }],
            ..Default::default()
        };
        let cells = placed_cells(&cell_table);
        let inner: Vec<Option<usize>> = cells[0]
            .content
            .iter()
            .filter_map(|b| match b {
                EmitBlock::Table(t) => Some(t.holder_para),
                _ => None,
            })
            .collect();
        assert_eq!(inner, vec![Some(4)], "칸 안");
    }

    /// #537: a table read from a binary `.hwp` keeps its all-zero 바깥 여백 as 0 — the binary
    /// always stores the field, so zero is a real value. A table with no source keeps the legacy
    /// 283 box for "unknown". (Writing 283 for the `.hwp` table made it 566 HWPUNIT taller after
    /// conversion and pushed it onto the next page.)
    #[test]
    fn zero_outer_margin_is_kept_for_hwp5_tables_only() {
        let emit = |source: Option<SourceFormat>, padding: Option<[i32; 4]>| {
            let mut doc = parse_semantic(&showcase()).unwrap();
            let cell = Cell {
                row: 0,
                col: 0,
                blocks: vec![Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        char_shape: 0,
                        content: vec![Inline::Text("칸".into())],
                        ..Default::default()
                    }],
                    dirty: Dirty(true),
                    ..Default::default()
                })],
                dirty: Dirty(true),
                ..Default::default()
            };
            let sec = doc.sections.get_mut(0).unwrap();
            sec.blocks.push(Block::Table(Table {
                rows: 1,
                cols: 1,
                cells: vec![cell],
                col_widths: vec![8000],
                row_heights: vec![1500],
                padding,
                provenance: Provenance { source, raw: None },
                dirty: Dirty(true),
                ..Default::default()
            }));
            sec.dirty.mark();
            let out = serialize(&doc).unwrap();
            let pkg = Package::open(&out).unwrap();
            let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
            // The pushed table is the section's last table (the base document has its own tables).
            let sec0 = sec0[sec0.rfind("<hp:tbl ").expect("a table")..].to_string();
            let doc2 = parse_semantic(&out).unwrap();
            let t = doc2.sections[0]
                .blocks
                .iter()
                .rev()
                .find_map(|b| match b {
                    Block::Table(t) => Some(t.clone()),
                    _ => None,
                })
                .expect("the table survives");
            (
                sec0,
                [
                    t.outer_margin_left,
                    t.outer_margin_right,
                    t.outer_margin_top,
                    t.outer_margin_bottom,
                ],
            )
        };
        let read = Some([510, 510, 141, 141]); // the .hwp readers capture padding with the margins
        let zero = r#"<hp:outMargin left="0" right="0" top="0" bottom="0"/>"#;
        let legacy = r#"<hp:outMargin left="283" right="283" top="283" bottom="283"/>"#;
        let (xml, reopened) = emit(Some(SourceFormat::Hwp5), read);
        assert!(
            xml.contains(zero),
            ".hwp 표의 바깥 여백 0 은 실제 값으로 적는다"
        );
        assert_eq!(reopened, [0; 4], "다시 열어도 0");
        for (source, padding, why) in [
            (None, None, "출처 없는 표(편집기로 넣은 표)"),
            (
                Some(SourceFormat::Hwpx),
                read,
                "HWPX 표(outMargin 속성이 없으면 0 으로 읽힌다)",
            ),
            (
                Some(SourceFormat::Hwp5),
                None,
                "JSX 로 거친 .hwp 표(여백을 싣지 않는다)",
            ),
        ] {
            let (xml, reopened) = emit(source, padding);
            assert!(xml.contains(legacy), "{why}: 0 은 「모름」 — 기존 283 상자");
            assert_eq!(reopened, [283; 4], "{why}");
        }
    }

    /// #467: a floating table (글 앞으로 · 직인 상자) keeps its wrap, z-order and offsets — emitted
    /// inline it took a line of flow space and pushed the 기안문 onto a second page in Hancom. A
    /// table without `float_placement` keeps the legacy inline `<hp:pos>` byte-for-byte.
    #[test]
    fn floating_table_emits_its_wrap_and_offsets() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let cell = |text: &str| Cell {
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                dirty: Dirty(true),
                ..Default::default()
            })],
            dirty: Dirty(true),
            ..Default::default()
        };
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Table(Table {
            rows: 1,
            cols: 1,
            cells: vec![cell("직인")],
            col_widths: vec![5139],
            row_heights: vec![4895],
            treat_as_char: Some(false),
            float_placement: Some(TableFloat {
                text_wrap: "IN_FRONT_OF_TEXT".into(),
                vert_rel_to: "PARA".into(),
                horz_rel_to: "COLUMN".into(),
                vert_align: "TOP".into(),
                horz_align: "LEFT".into(),
                vert_offset: 1124,
                horz_offset: 24802,
                z_order: 2,
            }),
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.blocks.push(Block::Table(Table {
            rows: 1,
            cols: 1,
            cells: vec![cell("인라인")],
            col_widths: vec![8000],
            row_heights: vec![1500],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        let head = |text: &str| {
            let at = sec0.find(&format!("<hp:t>{text}")).unwrap();
            let t = sec0[..at].rfind("<hp:tbl ").unwrap();
            sec0[t..t + sec0[t..].find("<hp:tr").unwrap()].to_string()
        };
        let float = head("직인");
        assert!(float.contains(r#"zOrder="2""#), "{float}");
        assert!(float.contains(r#"textWrap="IN_FRONT_OF_TEXT""#), "{float}");
        assert!(
            float.contains(r#"<hp:pos treatAsChar="0" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="1124" horzOffset="24802"/>"#),
            "{float}"
        );
        let inline = head("인라인");
        assert!(inline.contains(r#"zOrder="0""#), "{inline}");
        assert!(inline.contains(r#"textWrap="TOP_AND_BOTTOM""#), "{inline}");
        assert!(
            inline.contains(r#"<hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>"#),
            "{inline}"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    /// 054: 표만 앵커하는 빈 문단은 방출에서 생략된다(표 래퍼 <hp:p>가 앵커 역할) — 왕복마다 표당
    /// 빈 줄이 하나씩 자라는 증식을 막는다. 앵커의 쪽나누기는 래퍼로 이관된다.
    #[test]
    fn pure_table_anchor_paragraph_is_elided_and_break_rides_wrapper() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            is_table_anchor: true,
            page_break_before: true,
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.blocks.push(Block::Table(Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                blocks: vec![],
                dirty: Dirty(true),
                ..Default::default()
            }],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        // 래퍼가 쪽나누기를 이어받고, 별도의 빈 앵커 <hp:p>는 추가되지 않는다. (showcase 원본에도
        // 표가 있으므로 마지막 <hp:tbl> = 방금 append 된 표를 본다.)
        let tbl_at = sec0.rfind("<hp:tbl").expect("table emitted");
        let wrapper_open = sec0[..tbl_at].rfind("<hp:p ").expect("wrapper <hp:p>");
        assert!(
            sec0[wrapper_open..tbl_at].contains(r#"pageBreak="1""#),
            "앵커의 쪽나누기가 래퍼로 이관"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn synthesizes_parapr_with_doubled_default_margins() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        // center align + 20pt first-line indent (2000 HWPUNIT)
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Center,
            indent: 2000,
            ..Default::default()
        });
        let center_idx = doc.para_shapes.len() - 1;
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("가운데".into())],
                ..Default::default()
            }],
            para_shape: center_idx,
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        assert_eq!(
            header.matches("<hh:paraProperties").count(),
            1,
            "container not duplicated"
        );
        assert!(
            header.contains(r#"horizontal="CENTER""#),
            "center align synthesized"
        );
        // hp:case intent=2000, hp:default intent=4000 (doubled)
        assert!(
            header.contains(r#"<hc:intent value="2000""#),
            "case intent = V"
        );
        assert!(
            header.contains(r#"<hc:intent value="4000""#),
            "default intent = 2V (doubled)"
        );
        let doc2 = parse_semantic(&out).unwrap();
        assert!(doc2.plain_text().contains("가운데"));
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn table_cell_merge_and_shade_synthesize() {
        // A 2-col table: row0 has one cell spanning both columns + a shade; row1 has two cells.
        let mut doc = parse_semantic(&showcase()).unwrap();
        let shade = Color::from_hex("#DDEBF7").unwrap();
        let mk = |row, col, cspan, text: &str, sh: Option<Color>| Cell {
            row,
            col,
            col_span: cspan,
            row_span: 1,
            shade_color: sh,
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                dirty: Dirty(true),
                ..Default::default()
            })],
            dirty: Dirty(true),
            ..Default::default()
        };
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Table(Table {
            rows: 2,
            cols: 2,
            cells: vec![
                mk(0, 0, 2, "머리(병합)", Some(shade)),
                mk(1, 0, 1, "A", None),
                mk(1, 1, 1, "B", None),
            ],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let xml = String::from_utf8_lossy(&out);
        let pkg = Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        // a shaded borderFill was synthesized with the requested face color
        assert!(
            header.contains(r##"faceColor="#DDEBF7""##),
            "shade borderFill synthesized"
        );
        assert_eq!(
            header.matches("<hh:borderFills").count(),
            1,
            "container balanced"
        );
        let _ = xml;
        let doc2 = parse_semantic(&out).unwrap();
        assert!(doc2.plain_text().contains("머리(병합)") && doc2.plain_text().contains("A"));
        // the merged cell round-trips with colSpan 2
        let merged = doc2
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Table(t) => t.cells.iter().find(|c| c.col_span == 2).cloned(),
                _ => None,
            });
        assert!(merged.is_some(), "merged colSpan=2 cell round-trips");
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn page_layout_edit_patches_secpr() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let sec = doc.sections.get_mut(0).unwrap();
        // landscape A4 + 30mm margins (8504 HWPUNIT)
        sec.page = PageSetup {
            width: 84188,
            height: 59528,
            margin_left: 8504,
            margin_right: 8504,
            margin_top: 8504,
            margin_bottom: 8504,
            // 머리말/꼬리말도 편집 대상이다(이슈 074): 본문 상자를 실제로 줄이는 값이라
            // 스켈레톤 기본값(4252)을 남겨 두면 무편집 왕복에서 쪽수가 늘어난다.
            margin_header: 1417,
            margin_footer: 1417,
            margin_gutter: 0,
            landscape: true,
            columns: 1,
            hide_first_empty_line: false,
        };
        sec.page_edited = true;
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let xml = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        let pp = &xml[xml.find("<hp:pagePr").unwrap()..];
        let pp = &pp[..pp.find('>').unwrap()];
        assert!(
            pp.contains(r#"width="84188""#) && pp.contains(r#"height="59528""#),
            "landscape dims: {pp}"
        );
        let m = &xml[xml.find("<hp:margin").unwrap()..];
        let m = &m[..m.find("/>").unwrap()];
        assert!(
            m.contains(r#"left="8504""#) && m.contains(r#"top="8504""#),
            "margins patched: {m}"
        );
        assert!(
            m.contains(r#"header="1417""#)
                && m.contains(r#"footer="1417""#)
                && m.contains(r#"gutter="0""#),
            "머리말/꼬리말/제본 여백까지 기록된다(074): {m}"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn in_place_edit_reemits_only_the_edited_paragraph() {
        // #003-full first slice: bold+red ONE run of an EXISTING paragraph, re-emit it in place,
        // keep every other paragraph byte-identical.
        let mut doc = parse_semantic(&showcase()).unwrap();
        let orig_section = {
            let pkg = Package::open(&showcase()).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };
        // doc.char_shapes[0] == default (reserved by parse); add bold+red at index 1.
        doc.char_shapes.push(CharShape {
            bold: true,
            text_color: Color::from_hex("#C00000").unwrap(),
            ..Default::default()
        });
        let red_bold = 1usize;

        // Pick a SIMPLE multi-run paragraph and capture an UNEDITED one's exact bytes.
        let sec = doc.sections.get_mut(0).unwrap();
        let mut unedited_bytes: Option<String> = None;
        let mut edited = false;
        for b in sec.blocks.iter_mut() {
            if let Block::Paragraph(p) = b {
                let Some(src) = p.source.clone() else {
                    continue;
                };
                if !src.simple {
                    continue;
                }
                if !edited && p.runs.len() >= 2 {
                    p.runs[0].char_shape = red_bold; // re-format the first run
                    p.dirty.mark();
                    edited = true;
                } else if unedited_bytes.is_none() {
                    unedited_bytes = Some(orig_section[src.span.0..src.span.1].to_string());
                }
            }
        }
        assert!(edited, "found a simple multi-run paragraph to edit");
        let untouched = unedited_bytes.expect("captured an unedited paragraph's bytes");
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        let new_section =
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();

        // A bold+red charPr was synthesized; the edited run references it.
        assert!(
            header.contains("<hh:bold/>") && header.contains(r##"textColor="#C00000""##),
            "bold+red charPr synthesized"
        );
        // The UNEDITED paragraph's bytes survive verbatim (relocated but byte-identical).
        assert!(
            new_section.contains(&untouched),
            "unedited paragraph is byte-preserved"
        );
        // Round-trips + text preserved + opens.
        let doc2 = parse_semantic(&out).unwrap();
        assert!(
            doc2.plain_text().contains("이 문서는") && doc2.plain_text().contains("표와 셀 병합"),
            "text preserved"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
        // emit an artifact for oracle + visual cross-check (harmless side effect).
        let _ = std::fs::write(std::env::temp_dir().join("inplace-edit.hwpx"), &out);
    }

    /// P0 safety: an edited paragraph carrying `Inline::Raw` (a verbatim-preserved shape/chart/OLE/
    /// textbox) must NEVER be silently dropped by the in-place re-emit. `reemit_paragraph` keeps
    /// only `Inline::Text`, so the re-emit decision guards on Raw directly and routes a Raw-bearing
    /// paragraph through the open-tag-only path — keeping its body bytes (where the Raw object
    /// lives) verbatim. We model the Raw as carrying the paragraph's own original body bytes (its
    /// real provenance) and assert those survive the round-trip, even though `source.simple` is
    /// left `true` so the guard — not the parse-time `simple` proxy — is what saves the object.
    #[test]
    fn raw_bearing_edited_paragraph_is_preserved_not_dropped() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let orig_section = {
            let pkg = Package::open(&showcase()).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };

        // Find a simple, in-place-editable paragraph, capture its ORIGINAL body bytes, and replace
        // its AST runs with a single `Inline::Raw` carrying exactly those bytes — the faithful
        // shape of a Raw object that lives in the source span. `source.simple` stays true on
        // purpose: without the guard, `reemit_paragraph` would run and drop the Raw silently.
        let sec = doc.sections.get_mut(0).unwrap();
        let mut raw_body: Option<String> = None;
        for b in sec.blocks.iter_mut() {
            if let Block::Paragraph(p) = b {
                let Some(src) = p.source.as_ref() else {
                    continue;
                };
                if !src.simple || p.runs.is_empty() {
                    continue;
                }
                let para = &orig_section[src.span.0..src.span.1];
                let body = &para[para.find('>').unwrap() + 1..];
                raw_body = Some(body.to_string());
                p.runs = vec![Run {
                    char_shape: 0,
                    char_ref: None,
                    content: vec![Inline::Raw(RawPart {
                        tag: "hp:run".into(),
                        bytes: body.as_bytes().to_vec(),
                    })],
                }];
                p.dirty.mark();
                break;
            }
        }
        let raw_body = raw_body.expect("found a simple paragraph to carry an Inline::Raw");
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        let new_section = {
            let pkg = Package::open(&out).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };
        // The Raw object's bytes survive verbatim — they were NOT silently dropped on re-emit.
        assert!(
            new_section.contains(&raw_body),
            "Inline::Raw object preserved verbatim, not dropped"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    /// Phase 3: SetParaPr re-points a paragraph at a synthesized paraPr; the kept-verbatim open
    /// tag gets its `paraPrIDRef` patched, an unedited sibling stays byte-identical, and a
    /// runs-only (SetCharPr-style) edit keeps its open tag byte-verbatim (no spurious rewrite).
    #[test]
    fn setparapr_in_place_patches_parapridref_and_preserves_others() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let orig_section = {
            let pkg = Package::open(&showcase()).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };
        // Index 0 reserved (default); add a center-align paraPr (parser interns original pool
        // paraShapes at indices ≥1, so the pushed one is at the tail).
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        });
        let center = doc.para_shapes.len() - 1;

        let sec = doc.sections.get_mut(0).unwrap();
        let mut runsonly_open: Option<(String, (usize, usize))> = None;
        let mut unedited_bytes: Option<String> = None;
        let mut para_edited = false;
        for b in sec.blocks.iter_mut() {
            if let Block::Paragraph(p) = b {
                let Some(src) = p.source.clone() else {
                    continue;
                };
                if !src.simple {
                    continue;
                }
                if !para_edited {
                    p.para_shape = center; // SetParaPr → center align
                    p.dirty.mark();
                    para_edited = true;
                } else if runsonly_open.is_none() && !p.runs.is_empty() {
                    // A second simple para edited runs-only: its open tag must stay verbatim.
                    let open_end = orig_section[src.span.0..src.span.1].find('>').unwrap() + 1;
                    runsonly_open = Some((
                        orig_section[src.span.0..src.span.0 + open_end].to_string(),
                        src.span,
                    ));
                    p.dirty.mark(); // runs-only "edit": para_shape stays 0, style_name None
                } else if unedited_bytes.is_none() {
                    unedited_bytes = Some(orig_section[src.span.0..src.span.1].to_string());
                }
            }
        }
        assert!(para_edited, "found a simple paragraph to re-shape");
        let (runsonly_open_tag, _) = runsonly_open.expect("a runs-only edited paragraph");
        let untouched = unedited_bytes.expect("an unedited paragraph");
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        let new_section = {
            let pkg = Package::open(&out).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };
        // The unedited paragraph survives byte-verbatim.
        assert!(
            new_section.contains(&untouched),
            "unedited paragraph byte-preserved"
        );
        // The runs-only paragraph's open tag is unchanged (no spurious paraPrIDRef rewrite).
        assert!(
            new_section.contains(&runsonly_open_tag),
            "runs-only edit keeps its open tag verbatim"
        );

        // Parse-in (P1): the re-shaped paragraph now resolves to a center-align paraPr in the pool.
        let doc2 = parse_semantic(&out).unwrap();
        let found_center = doc2.sections[0].blocks.iter().any(|b| match b {
            Block::Paragraph(p) => p
                .source
                .as_ref()
                .and_then(|s| s.para_pr.as_deref())
                .and_then(|r| r.trim().parse::<u64>().ok())
                .and_then(|id| doc2.header_pools.para.get(&id))
                .map(|ps| ps.align == HorizontalAlign::Center)
                .unwrap_or(false),
            _ => false,
        });
        assert!(
            found_center,
            "edited paragraph resolves to a center-align paraPr"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
        let _ = std::fs::write(std::env::temp_dir().join("setparapr-inplace.hwpx"), &out);
    }

    // ---- W4.2: 구조 문단의 텍스트 구역 splice -------------------------------------------------

    /// `<hp:p>` bytes + the matching AST paragraph for the text-zone unit tests. `zone` is the
    /// PARAGRAPH-relative byte range of the text runs (the fn takes section-relative, so the
    /// helper offsets both by a non-zero `span.0` to prove the arithmetic).
    fn zone_case(
        para_xml: &str,
        zone: (usize, usize),
        runs: (usize, usize),
        ast_runs: Vec<Run>,
    ) -> (String, ParaSource, Paragraph) {
        const BASE: usize = 1234; // pretend the paragraph starts here in the section XML
        let src = ParaSource {
            span: (BASE, BASE + para_xml.len()),
            simple: false,
            text_zone: Some(TextZone {
                runs,
                span: (BASE + zone.0, BASE + zone.1),
                text_edited: true,
            }),
            ..Default::default()
        };
        let p = Paragraph {
            runs: ast_runs,
            source: Some(src.clone()),
            ..Default::default()
        };
        (para_xml.to_string(), src, p)
    }

    fn text_run(text: &str, char_ref: &str) -> Run {
        Run {
            char_ref: Some(char_ref.into()),
            content: vec![Inline::Text(text.into())],
            ..Default::default()
        }
    }

    /// #547 — 원래 id 가 없는 런(`SetParagraphText` 가 만든 새 런)은 원래 헤더 id 표로 찾는다. 원래 id 가 있는
    /// 런은 그 id 를 그대로 쓴다(같은 값의 다른 id 로 바꾸면 손대지 않은 런의 바이트가 바뀐다). 새로 만든
    /// 글자 모양 id 는 둘보다 앞선다.
    #[test]
    fn emit_text_run_finds_a_header_shape_for_a_run_without_its_own_id() {
        let mut plan = SynthPlan::default();
        plan.pool_char_ref.insert(3, "9".into());
        let fresh = Run {
            char_shape: 3,
            content: vec![Inline::Text("가".into())],
            ..Default::default()
        };
        assert_eq!(
            emit_text_run(&fresh, &plan, &mut TextWriter::fresh(false)),
            r#"<hp:run charPrIDRef="9"><hp:t>가</hp:t></hp:run>"#
        );
        let own = Run {
            char_ref: Some("7".into()),
            ..fresh.clone()
        };
        assert!(
            emit_text_run(&own, &plan, &mut TextWriter::fresh(false))
                .starts_with(r#"<hp:run charPrIDRef="7">"#),
            "원래 id 가 헤더 표보다 앞선다"
        );
        plan.char_ref.insert(3, "42".into());
        assert!(emit_text_run(&own, &plan, &mut TextWriter::fresh(false))
            .starts_with(r#"<hp:run charPrIDRef="42">"#));
        assert!(emit_text_run(&fresh, &plan, &mut TextWriter::fresh(false))
            .starts_with(r#"<hp:run charPrIDRef="42">"#));
    }

    /// secPr 호스트: 구조 런과 `<hp:linesegarray>` 를 뺀 **텍스트 런만** 새로 쓴다.
    #[test]
    fn text_zone_splice_keeps_secpr_and_replaces_only_the_text_run() {
        const STRUCT: &str = r#"<hp:run charPrIDRef="0"><hp:secPr id="x"><hp:pagePr width="59528"/></hp:secPr><hp:ctrl><hp:colPr id=""/></hp:ctrl></hp:run>"#;
        const TEXTRUN: &str = r#"<hp:run charPrIDRef="7"><hp:t>옛 제목</hp:t></hp:run>"#;
        let para = format!(
            "<hp:p id=\"1\" paraPrIDRef=\"0\">{STRUCT}{TEXTRUN}<hp:linesegarray><hp:lineseg textpos=\"0\"/></hp:linesegarray></hp:p>"
        );
        let zs = para.find(TEXTRUN).unwrap();
        let (para, src, p) = zone_case(
            &para,
            (zs, zs + TEXTRUN.len()),
            (1, 2),
            vec![
                Run::default(),           // 구조 런의 AST 그림자(텍스트 없음)
                text_run("새 제목", "7"), // 편집된 텍스트
            ],
        );
        let out = reemit_paragraph_text_zone(&para, &src, &p, &SynthPlan::default())
            .expect("zone splice applies");
        assert!(
            out.contains(STRUCT),
            "secPr/ctrl 런이 바이트 그대로 남아야 한다"
        );
        assert!(out.contains("<hp:t>새 제목</hp:t>"), "{out}");
        assert!(!out.contains("옛 제목"), "옛 텍스트가 남았다: {out}");
        assert!(
            !out.contains("linesegarray"),
            "텍스트가 바뀌었으니 조판 캐시는 버려야 한다: {out}"
        );
        assert!(out.contains(r#"charPrIDRef="7""#), "원 charPr 유지: {out}");
        assert!(out.ends_with("</hp:p>"), "{out}");
    }

    /// 개체 문단: 텍스트 구역 **밖**의 `<hp:pic>` 런은 손대지 않는다.
    #[test]
    fn text_zone_splice_preserves_an_object_run_outside_the_window() {
        const PIC: &str = r#"<hp:run charPrIDRef="0"><hp:pic><hc:img binaryItemIDRef="image1"/></hp:pic></hp:run>"#;
        const TEXTRUN: &str = r#"<hp:run charPrIDRef="3"><hp:t>옛 캡션</hp:t></hp:run>"#;
        let para = format!("<hp:p id=\"9\">{PIC}{TEXTRUN}</hp:p>");
        let zs = para.find(TEXTRUN).unwrap();
        let (para, src, p) = zone_case(
            &para,
            (zs, zs + TEXTRUN.len()),
            (1, 2),
            vec![Run::default(), text_run("새 캡션", "3")],
        );
        let out = reemit_paragraph_text_zone(&para, &src, &p, &SynthPlan::default()).unwrap();
        assert!(out.contains(PIC), "그림 런이 사라졌다: {out}");
        assert!(out.contains("새 캡션") && !out.contains("옛 캡션"), "{out}");
    }

    /// 스팬이 실제 바이트와 어긋나면(스테일) **거부** — 잘못 자르느니 편집을 포기한다.
    #[test]
    fn text_zone_splice_refuses_a_stale_span() {
        let para = r#"<hp:p id="1"><hp:run charPrIDRef="0"><hp:secPr/></hp:run><hp:run charPrIDRef="7"><hp:t>제목</hp:t></hp:run></hp:p>"#;
        for bad in [(5usize, 9usize), (0, para.len()), (12, 13)] {
            let (para_s, src, p) =
                zone_case(para, bad, (1, 2), vec![Run::default(), text_run("새", "7")]);
            assert!(
                reemit_paragraph_text_zone(&para_s, &src, &p, &SynthPlan::default()).is_none(),
                "스테일 스팬 {bad:?} 은 거부돼야 한다"
            );
        }
    }

    /// 구역 안에 개체가 끼어들면 거부 — 재출력이 그 개체를 조용히 버리게 두지 않는다.
    #[test]
    fn text_zone_splice_refuses_an_object_inside_the_window() {
        const TEXTRUN: &str = r#"<hp:run charPrIDRef="3"><hp:t>캡션</hp:t></hp:run>"#;
        let para = format!("<hp:p id=\"9\">{TEXTRUN}</hp:p>");
        let zs = para.find(TEXTRUN).unwrap();
        let (para, src, p) = zone_case(
            &para,
            (zs, zs + TEXTRUN.len()),
            (0, 1),
            vec![Run {
                content: vec![Inline::Text("캡션".into()), Inline::Bookmark("bm".into())],
                ..Default::default()
            }],
        );
        assert!(reemit_paragraph_text_zone(&para, &src, &p, &SynthPlan::default()).is_none());
    }

    #[test]
    fn strip_linesegarray_removes_full_and_self_closing_forms() {
        assert_eq!(
            strip_linesegarray("<a/><hp:linesegarray><hp:lineseg x=\"1\"/></hp:linesegarray><b/>"),
            "<a/><b/>"
        );
        assert_eq!(strip_linesegarray("<a/><hp:linesegarray/><b/>"), "<a/><b/>");
        assert_eq!(strip_linesegarray("<a/><b/>"), "<a/><b/>");
    }

    /// Phase 6: SetParaPr on a STRUCTURAL (non-simple) paragraph patches only its open tag — the
    /// secPr/ctrl body is preserved byte-verbatim. This is the safe non-simple editing path.
    #[test]
    fn setparapr_on_nonsimple_keeps_body_verbatim() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let orig_section = {
            let pkg = Package::open(&showcase()).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        });
        // Parser interns original pool paraShapes at indices ≥1; the pushed one is at the tail.
        let center = doc.para_shapes.len() - 1;

        // Capture a non-simple paragraph's original body bytes (everything after its open tag).
        let sec = doc.sections.get_mut(0).unwrap();
        let mut body: Option<String> = None;
        let mut open_tag: Option<String> = None;
        for b in sec.blocks.iter_mut() {
            if let Block::Paragraph(p) = b {
                let Some(src) = p.source.clone() else {
                    continue;
                };
                if src.simple {
                    continue;
                }
                let full = &orig_section[src.span.0..src.span.1];
                let oe = full.find('>').unwrap() + 1;
                open_tag = Some(full[..oe].to_string());
                body = Some(full[oe..].to_string()); // <hp:run>…secPr…</hp:run>…</hp:p>
                p.para_shape = center; // SetParaPr on a structural paragraph
                p.dirty.mark();
                break;
            }
        }
        let body = body.expect("a non-simple paragraph (secPr/ctrl/tbl)");
        let open_tag = open_tag.unwrap();
        assert!(
            body.contains("<hp:secPr") || body.contains("<hp:tbl") || body.contains("<hp:ctrl"),
            "captured a structural body"
        );
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        let new_section = {
            let pkg = Package::open(&out).unwrap();
            String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
        };
        // The structural BODY survives byte-verbatim; only the open tag's paraPrIDRef changed.
        assert!(
            new_section.contains(&body),
            "structural body bytes preserved verbatim"
        );
        assert!(
            !new_section.contains(&open_tag),
            "the open tag's paraPrIDRef was patched (differs)"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
        let _ = std::fs::write(std::env::temp_dir().join("setparapr-nonsimple.hwpx"), &out);
    }

    /// Phase 3: ApplyStyle re-points a paragraph at a named style; the open tag's `styleIDRef`
    /// (and the style's `paraPrIDRef`) are patched to the resolved pool entry.
    #[test]
    fn applystyle_in_place_patches_styleidref() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let header = {
            let pkg = Package::open(&showcase()).unwrap();
            String::from_utf8(pkg.read_header().unwrap()).unwrap()
        };
        let style = synth::parse_styles(&header);
        let target = style
            .get("개요 1")
            .expect("showcase has a '개요 1' style")
            .clone();

        let sec = doc.sections.get_mut(0).unwrap();
        let mut edited = false;
        for b in sec.blocks.iter_mut() {
            if let Block::Paragraph(p) = b {
                let Some(src) = p.source.clone() else {
                    continue;
                };
                if src.simple && !edited {
                    p.style_name = Some("개요 1".into());
                    p.dirty.mark();
                    edited = true;
                }
            }
        }
        assert!(edited, "found a simple paragraph to restyle");
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        let doc2 = parse_semantic(&out).unwrap();
        // Some edited paragraph now carries styleIDRef == 개요 1's id (and its paraPrIDRef).
        let restyled = doc2.sections[0].blocks.iter().any(|b| match b {
            Block::Paragraph(p) => p
                .source
                .as_ref()
                .map(|s| {
                    s.style.as_deref() == Some(target.id.as_str())
                        && s.para_pr.as_deref() == Some(target.para_pr.as_str())
                })
                .unwrap_or(false),
            _ => false,
        });
        assert!(
            restyled,
            "edited paragraph references the 개요 1 style + its paraPr"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn dedups_synthesized_charpr_against_existing_pool() {
        // FormattingShowcase has charPr id=7 = bold + textColor #1F4E79 (cloned from default id=0).
        // Requesting that exact shape must REUSE id=7, not append a duplicate (#003).
        let mut doc = parse_semantic(&showcase()).unwrap();
        let before = {
            let p = Package::open(&showcase()).unwrap();
            let h = String::from_utf8(p.read_header().unwrap()).unwrap();
            super::synth::max_pool_id(&h, "charProperties")
        };
        doc.char_shapes.push(CharShape {
            bold: true,
            text_color: Color::from_hex("#1F4E79").unwrap(),
            ..Default::default()
        });
        // The HWPX parser now interns the ORIGINAL pool shapes (indices ≥1), so the freshly-pushed
        // shape lands at the tail, not index 1.
        let reuse_idx = doc.char_shapes.len() - 1;
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: reuse_idx,
                content: vec![Inline::Text("기존 글자모양 재사용".into())],
                ..Default::default()
            }],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        let after = super::synth::max_pool_id(&header, "charProperties");
        assert_eq!(before, after, "no new charPr appended — existing id reused");
        // the appended run references the existing id 7
        let xml = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        let p = xml.rfind("기존 글자모양 재사용").unwrap();
        let run_start = xml[..p].rfind("<hp:run ").unwrap();
        let run_tag = &xml[run_start..xml[run_start..].find('>').unwrap() + run_start];
        assert!(
            run_tag.contains(r#"charPrIDRef="7""#),
            "reused existing charPr 7: {run_tag}"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn applies_named_style_and_outline_level() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("개요 1 제목".into())],
                ..Default::default()
            }],
            style_name: Some("개요 1".into()),
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let xml = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        // 개요 1 = style id 2, paraPr 10 (from the showcase styles pool)
        let p = xml.rfind("개요 1 제목").unwrap();
        let tag_start = xml[..p].rfind("<hp:p ").unwrap();
        let tag = &xml[tag_start..xml[tag_start..].find('>').unwrap() + tag_start];
        assert!(
            tag.contains(r#"styleIDRef="2""#),
            "styleIDRef resolved to 개요 1: {tag}"
        );
        assert!(
            tag.contains(r#"paraPrIDRef="10""#),
            "adopts the style's paraPr: {tag}"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn default_shape_does_not_synthesize() {
        let mut doc = parse_semantic(&showcase()).unwrap();
        doc.char_shapes.push(CharShape::default()); // index 0, no formatting
        let before = {
            let pkg = Package::open(&showcase()).unwrap();
            let h = String::from_utf8(pkg.read_header().unwrap()).unwrap();
            super::synth::max_pool_id(&h, "charProperties")
        };
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("기본 문단".into())],
                ..Default::default()
            }],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let pkg = Package::open(&out).unwrap();
        let after = super::synth::max_pool_id(
            &String::from_utf8(pkg.read_header().unwrap()).unwrap(),
            "charProperties",
        );
        assert_eq!(
            before, after,
            "default shape must NOT synthesize a new charPr"
        );
    }

    #[test]
    fn roundtrip_noedit_reopens_with_same_text() {
        let doc = parse_semantic(&sample()).unwrap();
        let out = serialize(&doc).unwrap();
        let doc2 = parse_semantic(&out).unwrap();
        assert_eq!(doc.plain_text(), doc2.plain_text());
        assert!(
            crate::export::validate_open_safety(&out).ok,
            "safety gate must pass on our output"
        );
    }

    #[test]
    fn append_paragraph_survives_roundtrip_and_keeps_original() {
        let mut doc = parse_semantic(&sample()).unwrap();
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("추가된 문단".into())],
                ..Default::default()
            }],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();
        let out = serialize(&doc).unwrap();
        let doc2 = parse_semantic(&out).unwrap();
        assert!(
            doc2.plain_text().contains("추가된 문단"),
            "appended paragraph must survive"
        );
        assert!(
            doc2.plain_text().contains("안녕하세요"),
            "original content must be preserved"
        );
        assert!(crate::export::validate_open_safety(&out).ok);
    }

    #[test]
    fn append_table_emits_native_tbl_and_survives_roundtrip() {
        // Build a 2×2 grid table (header + 1 body row) directly in the AST.
        let cell = |row, col, text: &str, bold: bool| Cell {
            row,
            col,
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: if bold { 1 } else { 0 },
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                dirty: Dirty(true),
                ..Default::default()
            })],
            dirty: Dirty(true),
            ..Default::default()
        };
        let mut doc = parse_semantic(&sample()).unwrap();
        let sec = doc.sections.get_mut(0).unwrap();
        sec.blocks.push(Block::Table(Table {
            rows: 2,
            cols: 2,
            cells: vec![
                cell(0, 0, "구분", true),
                cell(0, 1, "내용", true),
                cell(1, 0, "1", false),
                cell(1, 1, "승인", false),
            ],
            dirty: Dirty(true),
            ..Default::default()
        }));
        sec.dirty.mark();

        let out = serialize(&doc).unwrap();
        let doc2 = parse_semantic(&out).unwrap();
        let text = doc2.plain_text();
        assert!(
            text.contains("구분") && text.contains("승인"),
            "table cells must survive: {text}"
        );
        assert!(text.contains("안녕하세요"), "original content preserved");
        assert!(
            crate::export::validate_open_safety(&out).ok,
            "open-safety gate must pass"
        );
        // round-trip must yield a real Table block (not flattened to text paragraphs)
        let has_table = doc2.sections.iter().any(|s| {
            s.blocks
                .iter()
                .any(|b| matches!(b, Block::Table(t) if t.cols >= 2 && t.rows >= 2))
        });
        assert!(has_table, "round-trip must yield a native Table block");
    }

    // ── FROM-SCRATCH (HWP5→HWPX converter) ────────────────────────────────────────────────────

    #[test]
    fn from_scratch_single_section_synthesizes_openable_hwpx() {
        // A doc with NO original HWPX provenance — exactly what lifting a binary .hwp produces.
        // Before this path, serialize() errored "no original HWPX provenance (parse an HWPX first)".
        let mut doc = SemanticDoc::default();
        let mut sec = Section::default();
        for t in ["첫째 문단입니다.", "둘째 문단입니다."] {
            sec.blocks.push(Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(t.into())],
                    ..Default::default()
                }],
                ..Default::default()
            }));
        }
        doc.sections.push(sec);
        assert!(
            doc.passthrough.parts.is_empty(),
            "precondition: no HWPX provenance"
        );

        let out = serialize(&doc)
            .expect("from-scratch serialize must succeed without original provenance");
        // A valid, openable HWPX (the synthesis path's correctness gate).
        assert!(
            crate::export::validate_open_safety(&out).ok,
            "from-scratch output must be open-safe"
        );
        // …that round-trips the text. (The Skeleton's secPr-carrier stub adds one leading empty
        // paragraph; the lifted text follows it in order.)
        let doc2 = parse_semantic(&out).unwrap();
        let text = doc2.plain_text();
        assert!(
            text.contains("첫째 문단입니다."),
            "first paragraph survives: {text}"
        );
        assert!(
            text.contains("둘째 문단입니다."),
            "second paragraph survives: {text}"
        );
        // serialize_from_scratch clones — the caller's doc is untouched (no provenance, no dirty).
        assert!(
            doc.passthrough.parts.is_empty(),
            "input doc must not be mutated"
        );
        assert!(
            !doc.sections[0].dirty.is_dirty(),
            "input doc must not be dirtied"
        );
    }

    /// A converted document brings its 글머리표: one definition for the paragraphs that share it, and each
    /// paragraph's own level and tick. The template header has no bullet pool.
    #[test]
    fn from_scratch_keeps_the_bullets_of_its_paragraphs() {
        let tick = Bullet {
            mark: "☐".into(),
            checked_mark: "☑".into(),
            checkable: true,
            ..Default::default()
        };
        let dot = Bullet {
            mark: "<●>".into(),
            text_offset: 300,
            text_offset_percent: false,
            auto_indent: false,
            ..Default::default()
        };
        let bullets =
            [(&tick, 0, false), (&tick, 0, true), (&dot, 2, false)].map(|(def, level, checked)| {
                ParaBullet {
                    def: def.clone(),
                    level,
                    checked,
                }
            });
        let mut doc = SemanticDoc::default();
        doc.para_shapes.push(ParaShape::default());
        doc.para_shapes.extend(bullets.iter().map(|b| ParaShape {
            bullet: Some(Box::new(b.clone())),
            ..Default::default()
        }));
        doc.sections.push(Section {
            blocks: (0..4)
                .map(|para_shape| {
                    Block::Paragraph(Paragraph {
                        para_shape,
                        runs: vec![Run {
                            content: vec![Inline::Text(format!("문단 {para_shape}"))],
                            ..Default::default()
                        }],
                        ..Default::default()
                    })
                })
                .collect(),
            ..Default::default()
        });
        let out = serialize(&doc).unwrap();
        assert!(crate::export::validate_open_safety(&out).ok);
        let header = Package::open(&out)
            .and_then(|p| p.read_part("Contents/header.xml"))
            .unwrap();
        let header = String::from_utf8(header).unwrap();
        assert!(header.contains("<hh:bullets itemCnt=\"2\">"));
        assert!(header.find("</hh:bullets>") < header.find("<hh:paraProperties"));

        let again = parse_semantic(&out).unwrap();
        let read: Vec<_> = again.sections[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => {
                    Some(again.para_shapes[p.para_shape].bullet.as_deref().cloned())
                }
                Block::Table(_) => None,
            })
            .collect();
        let [a, b, c] = bullets;
        // The template's own first paragraph comes before the document's.
        assert_eq!(read, [None, None, Some(a), Some(b), Some(c)]);
    }

    #[test]
    fn from_scratch_header_splices_after_secpr() {
        let mut doc = SemanticDoc::default();
        let mut sec = Section::default();
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("본문".into())],
                ..Default::default()
            }],
            ..Default::default()
        }));
        sec.decorations.push(PageDecoration {
            kind: DecoKind::Header,
            apply: ApplyPage::Both,
            from_source: false,
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text("머리말텍스트".into())],
                    ..Default::default()
                }],
                ..Default::default()
            })],
        });
        doc.sections.push(sec);

        let out = serialize(&doc).expect("header doc serializes");
        assert!(
            crate::export::validate_synthesis_safety(&out).ok,
            "header output open-safe"
        );
        let pkg = Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        // The header ctrl is spliced AFTER </hp:secPr> (the secPr-carrier run) + carries its body.
        let secpr = sec0.find("</hp:secPr>").expect("secPr present");
        let header = sec0.find(r#"<hp:header id"#).expect("header present");
        assert!(header > secpr, "header spliced after secPr");
        // #358: Hancom's order is secPr → colPr ctrl → header/footer. A header spliced between
        // secPr and colPr made Hancom draw the section with default margins (right-edge clipping).
        let col_pr = sec0.find("<hp:colPr").expect("Skeleton colPr present");
        assert!(col_pr > secpr, "colPr follows secPr");
        assert!(
            header > col_pr,
            "header must come AFTER the colPr ctrl (#358):\n{sec0}"
        );
        assert!(
            sec0.contains(r#"applyPageType="BOTH""#) && sec0.contains("머리말텍스트"),
            "header body text emitted"
        );
    }

    /// The first paragraph is as tall as its own character: the blank page's line record goes, and the runs of the
    /// section setup and the page number take that character. The header's paragraphs keep theirs.
    #[test]
    fn the_stub_takes_the_character_of_the_first_content() {
        let stub = r#"<hs:sec><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0"><hp:run charPrIDRef="0"><hp:secPr id=""/><hp:ctrl><hp:header id="1"><hp:subList id=""><hp:p id="2"><hp:run charPrIDRef="0"><hp:t>머리</hp:t></hp:run></hp:p></hp:subList></hp:header></hp:ctrl></hp:run><hp:run charPrIDRef="0"><hp:t/></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertsize="1000"/></hp:linesegarray><hp:run charPrIDRef="0"><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER"/></hp:ctrl></hp:run></hp:p></hs:sec>"#;
        let mut s = stub.to_string();
        let piece = r#"<hp:p id="9" paraPrIDRef="3" styleIDRef="0" pageBreak="0"><hp:run charPrIDRef="7"><hp:t></hp:t></hp:run></hp:p>"#;
        assert!(merge_first_block_into_stub(&mut s, piece));
        assert_eq!(
            s,
            r#"<hs:sec><hp:p id="0" paraPrIDRef="3" styleIDRef="0" pageBreak="0"><hp:run charPrIDRef="7"><hp:secPr id=""/><hp:ctrl><hp:header id="1"><hp:subList id=""><hp:p id="2"><hp:run charPrIDRef="0"><hp:t>머리</hp:t></hp:run></hp:p></hp:subList></hp:header></hp:ctrl></hp:run><hp:run charPrIDRef="7"><hp:t/></hp:run><hp:run charPrIDRef="7"><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER"/></hp:ctrl></hp:run><hp:run charPrIDRef="7"><hp:t></hp:t></hp:run></hp:p></hs:sec>"#
        );
    }

    /// #358: the splice point skips exactly the colPr ctrl that follows `</hp:secPr>` — and nothing
    /// else (no colPr → unchanged; another ctrl first → unchanged).
    #[test]
    fn after_col_pr_ctrl_skips_only_a_leading_colpr_ctrl() {
        let s = r#"<hp:secPr></hp:secPr><hp:ctrl><hp:colPr id="" colCount="1"/></hp:ctrl><hp:t/>"#;
        let at = s.find("</hp:secPr>").unwrap() + "</hp:secPr>".len();
        let got = after_col_pr_ctrl(s, at);
        assert_eq!(&s[got..], "<hp:t/>");

        let none = r#"<hp:secPr></hp:secPr><hp:t/>"#;
        let at = none.find("</hp:secPr>").unwrap() + "</hp:secPr>".len();
        assert_eq!(after_col_pr_ctrl(none, at), at);

        let other =
            r#"<hp:secPr></hp:secPr><hp:ctrl><hp:header/></hp:ctrl><hp:ctrl><hp:colPr/></hp:ctrl>"#;
        let at = other.find("</hp:secPr>").unwrap() + "</hp:secPr>".len();
        assert_eq!(after_col_pr_ctrl(other, at), at);
    }

    /// 회귀 잠금: HWPX 에서 **파싱된** 머리말(`from_source`)은 편집으로 섹션이 dirty 가 되어도
    /// 다시 합성해 끼우지 않는다 — 원본 섹션 XML 이 이미 그 `<hp:header>` 를 담고 있어서
    /// 끼우면 저장할 때마다 머리말이 하나씩 늘어난다.
    #[test]
    fn parsed_header_is_not_respliced_when_the_section_is_edited() {
        let section = concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?><hs:sec xmlns:hs="s" xmlns:hp="p">"#,
            r#"<hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:secPr id=""><hp:pagePr width="59528" height="84188"><hp:margin header="0" footer="0" gutter="0" left="0" right="0" top="0" bottom="0"/></hp:pagePr></hp:secPr>"#,
            r#"<hp:ctrl><hp:header id="5" applyPageType="ODD"><hp:subList><hp:p><hp:run><hp:t>ZZHEADERZZ</hp:t></hp:run></hp:p></hp:subList></hp:header></hp:ctrl></hp:run></hp:p>"#,
            r#"<hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>본문</hp:t></hp:run></hp:p></hs:sec>"#
        );
        let hpf = r#"<opf:package xmlns:opf="opf"><opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/><opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/></opf:manifest><opf:spine><opf:itemref idref="section0"/></opf:spine></opf:package>"#;
        let bytes = crate::parse::tests::build_test_hwpx(&[
            ("mimetype", b"application/hwp+zip"),
            ("Contents/header.xml", b"<hh:head></hh:head>"),
            ("Contents/section0.xml", section.as_bytes()),
            ("Contents/content.hpf", hpf.as_bytes()),
        ]);

        let mut doc = parse_semantic(&bytes).expect("parse");
        assert_eq!(
            doc.sections[0].decorations.len(),
            1,
            "머리말이 IR 에 들어옴"
        );
        assert!(doc.sections[0].decorations[0].from_source);

        // 섹션을 dirty 로 만든다(편집 시뮬레이션) → patch_section_xml 경로가 돈다.
        doc.sections[0].dirty.mark();
        let out = serialize(&doc).expect("serialize");
        let pkg = Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert_eq!(
            sec0.matches("<hp:header").count(),
            1,
            "머리말이 중복 삽입됐다:\n{sec0}"
        );
        assert_eq!(sec0.matches("ZZHEADERZZ").count(), 1);
    }

    #[test]
    fn from_scratch_endnote_emits_ctrl_with_body() {
        // An endnote: an inline marker in a run whose body (a paragraph) is recursed into a subList.
        let mut doc = SemanticDoc::default();
        let mut sec = Section::default();
        let note = NoteRef {
            kind: NoteKind::End,
            number: 1,
            prefix_char: 0,
            suffix_char: 41,
            inst_id: 7,
            body: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text("미주 본문".into())],
                    ..Default::default()
                }],
                ..Default::default()
            })],
        };
        sec.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("본문".into()), Inline::Note(note)],
                ..Default::default()
            }],
            ..Default::default()
        }));
        doc.sections.push(sec);

        let out = serialize(&doc).expect("endnote doc serializes");
        assert!(
            crate::export::validate_synthesis_safety(&out).ok,
            "endnote output open-safe"
        );
        let pkg = Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert!(
            sec0.contains(r#"<hp:endNote number="1""#),
            "endNote ctrl emitted"
        );
        assert!(sec0.contains("<hp:subList"), "note body subList emitted");
        // 왕복: 참조 문단은 본문에, 미주 본문은 **본문이 아니라** `Inline::Note` 안에 있어야 한다.
        // (예전엔 파서가 미주 본문을 섹션 루트 블록으로 흘려서 plain_text 로 잡혔다 — 그게 버그였다.)
        let re = parse_semantic(&out).unwrap();
        let text = re.plain_text();
        assert!(text.contains("본문"), "참조 텍스트: {text}");
        assert!(
            !text.contains("미주 본문"),
            "미주 본문이 본문으로 샜다: {text}"
        );
        let mut notes = Vec::new();
        for sec in &re.sections {
            collect_note_text(&sec.blocks, &mut notes);
        }
        assert!(
            notes.iter().any(|t| t.contains("미주 본문")),
            "미주 본문이 Inline::Note 로 보존되어야 한다: {notes:?}"
        );
    }

    /// 블록 트리를 훑어 각주/미주 본문 텍스트를 모은다(테스트 헬퍼).
    fn collect_note_text(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    for r in &p.runs {
                        for inl in &r.content {
                            if let Inline::Note(nr) = inl {
                                let mut s = SemanticDoc::default();
                                s.sections.push(Section {
                                    blocks: nr.body.clone(),
                                    ..Default::default()
                                });
                                out.push(s.plain_text());
                                collect_note_text(&nr.body, out);
                            }
                        }
                    }
                }
                Block::Table(t) => {
                    for c in &t.cells {
                        collect_note_text(&c.blocks, out);
                    }
                }
            }
        }
    }

    #[test]
    fn from_scratch_multi_section_emits_all_sections_and_spine() {
        // v2: a multi-section from-scratch doc emits Contents/section0.xml + section1.xml, both
        // registered in content.hpf (manifest + spine), and stays open-safe.
        let mut doc = SemanticDoc::default();
        for t in ["첫 구역 본문.", "둘째 구역 본문."] {
            let mut sec = Section::default();
            sec.blocks.push(Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(t.into())],
                    ..Default::default()
                }],
                ..Default::default()
            }));
            doc.sections.push(sec);
        }
        let out = serialize(&doc).expect("multi-section from-scratch must serialize");
        assert!(
            crate::export::validate_synthesis_safety(&out).ok,
            "multi-section output open-safe"
        );

        let pkg = Package::open(&out).unwrap();
        let secs = pkg.section_part_names();
        assert!(
            secs.iter().any(|n| n.ends_with("section0.xml")),
            "section0 present: {secs:?}"
        );
        assert!(
            secs.iter().any(|n| n.ends_with("section1.xml")),
            "section1 appended: {secs:?}"
        );
        let hpf = String::from_utf8(pkg.read_part("Contents/content.hpf").unwrap()).unwrap();
        assert!(
            hpf.contains(r#"href="Contents/section1.xml""#),
            "section1 in manifest"
        );
        assert!(hpf.contains(r#"idref="section1""#), "section1 in spine");

        // #357: header.xml declares as many sections as it ships — Hancom drops any past secCnt.
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        assert!(
            header.contains(r#"secCnt="2""#),
            "secCnt must equal the 2 section parts: {}",
            &header[..header.find('>').map_or(header.len(), |i| i + 1).min(300)]
        );

        // Both sections' text round-trips.
        let re = parse_semantic(&out).unwrap();
        let text = re.plain_text();
        assert!(
            text.contains("첫 구역 본문.") && text.contains("둘째 구역 본문."),
            "both sections: {text}"
        );
    }

    /// #357: `set_head_sec_cnt` rewrites only the `<hh:head>` open tag, and inserts the attr when absent.
    #[test]
    fn set_head_sec_cnt_touches_only_the_head_tag() {
        let h = r#"<?xml version="1.0"?><hh:head version="1.4" secCnt="1"><hh:x secCnt="1"/></hh:head>"#;
        assert_eq!(
            set_head_sec_cnt(h, 3),
            r#"<?xml version="1.0"?><hh:head version="1.4" secCnt="3"><hh:x secCnt="1"/></hh:head>"#
        );
        assert_eq!(
            set_head_sec_cnt(r#"<hh:head version="1.4"><a/></hh:head>"#, 2),
            r#"<hh:head version="1.4" secCnt="2"><a/></hh:head>"#
        );
    }

    /// #357: the synthesis gate blocks a header whose secCnt disagrees with the section parts.
    #[test]
    fn synthesis_safety_blocks_sec_cnt_mismatch() {
        let mut doc = SemanticDoc::default();
        for _ in 0..2 {
            doc.sections.push(Section::default());
        }
        let good = serialize(&doc).unwrap();
        assert!(crate::export::validate_synthesis_safety(&good).ok);

        // Re-pack the same package with the header's secCnt forced back to 1.
        let pkg = Package::open(&good).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        let bad_header = set_head_sec_cnt(&header, 1);
        let mut zin = ZipArchive::new(Cursor::new(good.clone())).unwrap();
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zin.len() {
            let f = zin.by_index_raw(i).unwrap();
            if f.name().ends_with("header.xml") {
                let name = f.name().to_string();
                drop(f);
                out.start_file(name, SimpleFileOptions::default()).unwrap();
                out.write_all(bad_header.as_bytes()).unwrap();
            } else {
                out.raw_copy_file(f).unwrap();
            }
        }
        let bad = out.finish().unwrap().into_inner();
        let report = crate::export::validate_synthesis_safety(&bad);
        assert!(!report.ok, "secCnt=1 with 2 sections must block");
        assert!(
            report.blocking.iter().any(|b| b.contains("secCnt=1")),
            "{:?}",
            report.blocking
        );
    }

    // ---- #342 delete tombstones (synthetic sections — the shapes the fixtures don't carry) ----

    const SECPR: &str = r#"<hp:secPr id="" textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="59528" height="84188"/></hp:secPr><hp:ctrl><hp:colPr id="" type="NEWSPAPER" colCount="1"/></hp:ctrl>"#;

    fn tbl(text: &str) -> String {
        format!(
            r#"<hp:tbl rowCnt="1" colCnt="1" noAdjust="0"><hp:tr><hp:tc><hp:subList><hp:p id="9" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/></hp:tc></hp:tr></hp:tbl>"#
        )
    }

    fn section_of(xml: &str) -> Section {
        let mut blocks = Vec::new();
        crate::parse::parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default())
            .unwrap();
        Section {
            blocks,
            provenance: Provenance {
                source: Some(SourceFormat::Hwpx),
                raw: Some(xml.as_bytes().to_vec()),
            },
            ..Default::default()
        }
    }

    /// `Op::DeleteBlock`'s model mutation (the op crate is not a dependency here).
    fn delete_block(sec: &mut Section, i: usize) {
        match sec.blocks.remove(i) {
            Block::Paragraph(p) => sec.removed_spans.extend(p.source.map(|s| s.span)),
            Block::Table(t) => sec.removed_spans.extend(t.src_span),
        }
        sec.dirty.mark();
    }

    fn patched(sec: &Section) -> String {
        let raw = sec.provenance.raw.clone().unwrap();
        String::from_utf8(patch_section_xml(&raw, sec, None, &SynthPlan::default())).unwrap()
    }

    fn reparse(xml: &str) -> Vec<Block> {
        let mut blocks = Vec::new();
        crate::parse::parse_section(xml, &mut blocks, &mut Vec::new(), &Default::default())
            .unwrap();
        blocks
    }

    #[test]
    fn delete_secpr_paragraph_moves_the_secpr_run_onto_the_next_paragraph() {
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{SECPR}</hp:run><hp:run charPrIDRef="0"><hp:t>안내문</hp:t></hp:run></hp:p><hp:p id="2" paraPrIDRef="3"><hp:run charPrIDRef="0"><hp:t>본문</hp:t></hp:run></hp:p></hs:sec>"#
        );
        let mut sec = section_of(&xml);
        delete_block(&mut sec, 0);
        let out = patched(&sec);
        assert_eq!(out.matches("<hp:secPr").count(), 1, "{out}");
        assert!(!out.contains("안내문"));
        let blocks = reparse(&out);
        assert_eq!(blocks.len(), 1, "no stray secPr-only line: {out}");
        // The surviving paragraph kept its own open tag (paraPrIDRef="3") and now leads with secPr.
        assert!(out.contains(r#"<hp:p id="2" paraPrIDRef="3"><hp:run charPrIDRef="0"><hp:secPr"#));
    }

    #[test]
    fn delete_one_of_two_tables_in_a_secpr_host_keeps_the_other() {
        // The 르노 shape: section 1's first paragraph hosts secPr + a title table + a guide box.
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{SECPR}{}{}<hp:t></hp:t></hp:run><hp:linesegarray><hp:lineseg vertsize="9000"/></hp:linesegarray></hp:p><hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>본문</hp:t></hp:run></hp:p></hs:sec>"#,
            tbl("제목표"),
            tbl("표는 삭제 후 제출")
        );
        let mut sec = section_of(&xml);
        let guide = sec
            .blocks
            .iter()
            .position(
                |b| matches!(b, Block::Table(t) if format!("{:?}", t.cells).contains("삭제 후")),
            )
            .unwrap();
        delete_block(&mut sec, guide);
        let out = patched(&sec);
        assert!(!out.contains("삭제 후 제출"), "guide box cut");
        assert!(out.contains("제목표"), "sibling table kept");
        assert_eq!(out.matches("<hp:secPr").count(), 1);
        assert!(
            !out.contains("<hp:linesegarray"),
            "stale host layout cache dropped"
        );
    }

    #[test]
    fn stale_or_foreign_tombstones_are_ignored() {
        let xml = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run><hp:t>하나</hp:t></hp:run></hp:p><hp:p id="2"><hp:run><hp:t>둘</hp:t></hp:run></hp:p></hs:sec>"#;
        let mut sec = section_of(xml);
        sec.removed_spans = vec![(3, 9), (0, xml.len() + 10), (usize::MAX - 1, usize::MAX)];
        sec.dirty.mark();
        assert_eq!(patched(&sec), xml, "nothing cut, no panic");
    }

    #[test]
    fn verbatim_nested_table_rejects_preceding_run_and_self_closing_holders() {
        let inner = tbl("내부표");
        let check = |cell_orig: &str| {
            let sub = cell_orig.find("<hp:subList").unwrap();
            let open_end = sub + cell_orig[sub..].find('>').unwrap() + 1;
            let close = cell_orig.rfind("</hp:subList>").unwrap();
            let a = cell_orig.find(&inner).unwrap();
            let z = a + inner.len();
            let nt = Table {
                src_span: Some((a, z)),
                ..Default::default()
            };
            verbatim_nested_table(cell_orig, 0, open_end, close, &nt)
        };

        // 같은 <hp:p> 안에서 표 <hp:run> 앞에 다른 <hp:run> 이 있으면 AST 경로로 내려야 한다.
        let with_prev_run = format!(
            r#"<hp:tc><hp:subList><hp:p id="10" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>앞 글</hp:t></hp:run><hp:run charPrIDRef="0">{inner}<hp:t/></hp:run></hp:p></hp:subList></hp:tc>"#
        );
        assert!(
            check(&with_prev_run).is_none(),
            "preceding sibling <hp:run> in same <hp:p> must fall back to AST"
        );

        // 자기닫힘 <hp:p …/> 는 열린 홀더가 아니다.
        let self_closing_p = format!(
            r#"<hp:tc><hp:subList><hp:p id="10" paraPrIDRef="0"/><hp:run charPrIDRef="0">{inner}<hp:t/></hp:run></hp:subList></hp:tc>"#
        );
        assert!(
            check(&self_closing_p).is_none(),
            "self-closing <hp:p .../> must fall back to AST"
        );

        // 자기닫힘 <hp:run …/> 는 열린 홀더가 아니다.
        let self_closing_run = format!(
            r#"<hp:tc><hp:subList><hp:p id="10" paraPrIDRef="0"><hp:run charPrIDRef="0"/>{inner}</hp:p></hp:subList></hp:tc>"#
        );
        assert!(
            check(&self_closing_run).is_none(),
            "self-closing <hp:run .../> must fall back to AST"
        );

        // 대조: 표만 단독으로 감싼 열린 홀더(태그 사이 공백만 허용)는 verbatim 경로를 탄다.
        let clean = format!(
            r#"<hp:tc><hp:subList><hp:p id="10" paraPrIDRef="0"> <hp:run charPrIDRef="0">{inner}<hp:t/></hp:run></hp:p></hp:subList></hp:tc>"#
        );
        assert!(
            check(&clean).is_some(),
            "clean holder with only whitespace between <hp:p> and <hp:run> stays verbatim"
        );
    }

    #[test]
    fn dirty_nested_table_without_valid_span_does_not_duplicate_outer_table() {
        let inner = tbl("안쪽옛글");
        let xml = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:tbl id="100" rowCnt="1" colCnt="1" noAdjust="0"><hp:tr><hp:tc><hp:subList><hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0">{inner}<hp:t/></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="5000" height="2000"/></hp:tc></hp:tr></hp:tbl><hp:t/></hp:run></hp:p></hs:sec>"#
        );

        for (label, bad_span) in [("None", None), ("stale", Some((0, 5)))] {
            let mut sec = section_of(&xml);
            let Block::Table(outer) = &mut sec.blocks[0] else {
                panic!("expected outer table");
            };
            assert!(outer.src_span.is_some(), "{label}: outer has valid span");
            let Block::Table(nt) = &mut outer.cells[0].blocks[0] else {
                panic!("expected nested table");
            };
            nt.src_span = bad_span;
            nt.cells[0].blocks = vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text("무스팬새글".into())],
                    ..Default::default()
                }],
                dirty: Dirty(true),
                ..Default::default()
            })];
            nt.cells[0].dirty.mark();
            outer.dirty.mark();
            sec.dirty.mark();

            let out = patched(&sec);
            assert_eq!(
                out.matches("<hp:tbl").count(),
                2,
                "{label}: outer table must not be duplicated: {out}"
            );
            let top_tables = reparse(&out)
                .iter()
                .filter(|b| matches!(b, Block::Table(_)))
                .count();
            assert_eq!(
                top_tables, 1,
                "{label}: still 1 top-level table (no append)"
            );
            assert!(
                out.contains("무스팬새글"),
                "{label}: inner edit reached output"
            );
        }
    }
}
