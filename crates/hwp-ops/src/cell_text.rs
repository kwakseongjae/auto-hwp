//! #690 — changing the TEXT of a table-cell paragraph without losing what else the paragraph holds.
//!
//! A cell paragraph read from HWPX carries its non-text elements with a character position
//! ([`CellParaSource::elements`]); one lifted from a `.hwp` carries them as non-text [`Inline`]s. A cell
//! edit arrives as plain lines of styled runs, so the new lines are aligned with the old ones and every
//! element keeps its place beside the text that stayed. Where the new text gives no answer — text on BOTH
//! sides of something visible is replaced by one new text — the edit is refused with `invalid target: …`
//! and nothing changes.

use super::{delete_run_range, resolve_caret, run_text, CellField};
use hwp_model::prelude::*;

/// A piece of new text in one char shape.
struct Seg {
    shape: usize,
    char_ref: Option<String>,
    text: String,
}

/// One non-text element of a paragraph being rewritten.
#[derive(Clone)]
struct Elem {
    el: CellElement,
    inlines: Vec<Inline>,
    shape: usize,
}

/// One line of a cell: a whole paragraph, or a part of it between forced line breaks (`\n`).
struct OldLine {
    para: usize,
    text: Vec<char>,
    /// Elements of the line, `at` relative to the line.
    elems: Vec<Elem>,
    /// Text of an element (text box · caption) of a sibling paragraph — not this cell's to edit.
    frozen: bool,
}

/// One line of the rewritten cell.
struct OutLine {
    /// The old paragraph it belongs to (`None` = a new line).
    para: Option<usize>,
    /// Which line of the new text it is (`None` = an old line that stays only for its elements).
    line: Option<usize>,
    /// The line reads as it did.
    kept: bool,
    segs: Vec<(usize, String)>,
    elems: Vec<Elem>,
    frozen: bool,
}

fn element_of_inline(inline: &Inline) -> (String, CellElementRole) {
    use CellElementRole::*;
    match inline {
        Inline::Text(_) => ("t".into(), Marker),
        Inline::Image(_) => ("pic".into(), Object),
        Inline::Equation(_) => ("equation".into(), Object),
        Inline::Chart(_) => ("chart".into(), Object),
        Inline::FieldBegin(f) => (format!("fieldBegin:{}", f.field_type), FieldBegin(f.id)),
        Inline::FieldEnd(id) => ("fieldEnd".into(), FieldEnd(*id)),
        Inline::Bookmark(_) => ("bookmark".into(), Marker),
        Inline::Note(n) => (
            match n.kind {
                NoteKind::Foot => "footNote".into(),
                NoteKind::End => "endNote".into(),
            },
            Object,
        ),
        Inline::Raw(r) => (r.tag.clone(), Object),
        Inline::Shape(_) => ("shape".into(), Object),
    }
}

/// The paragraph's non-text elements, each with the [`Inline`]s that model it.
fn elements_of(p: &Paragraph) -> Vec<Elem> {
    let mut at = 0usize;
    let mut modeled = Vec::new();
    for run in &p.runs {
        for inline in &run.content {
            match inline {
                Inline::Text(t) => at += t.chars().count(),
                other => modeled.push((at, other.clone(), run)),
            }
        }
    }
    let Some(src) = &p.cell_source else {
        return modeled
            .into_iter()
            .map(|(at, inline, run)| {
                let (name, role) = element_of_inline(&inline);
                Elem {
                    el: CellElement {
                        at,
                        span: (0, 0),
                        name,
                        role,
                        char_ref: run.char_ref.clone(),
                        place: CellElementPlace::Run,
                        inlines: 1,
                    },
                    inlines: vec![inline],
                    shape: run.char_shape,
                }
            })
            .collect();
    };
    let fallback = p.runs.first().map_or(0, |r| r.char_shape);
    let mut modeled = modeled.into_iter();
    src.elements
        .iter()
        .map(|el| Elem {
            el: el.clone(),
            inlines: modeled
                .by_ref()
                .take(el.inlines)
                .map(|(_, inline, _)| inline)
                .collect(),
            shape: p
                .runs
                .iter()
                .find(|r| r.char_ref == el.char_ref)
                .map_or(fallback, |r| r.char_shape),
        })
        .collect()
}

/// Decides, over field markers in document order, which belong to a field of one of `kinds`. An end goes with
/// the innermost open start of its id, so another field that happens to share the id keeps its markers.
struct FieldPicker<'a> {
    kinds: &'a [CellField],
    open: Vec<(u32, bool)>,
}

impl FieldPicker<'_> {
    fn picks(&mut self, name: &str, role: CellElementRole) -> bool {
        match role {
            CellElementRole::FieldBegin(id) => {
                let kind = name.strip_prefix("fieldBegin:").unwrap_or_default();
                let hit = self
                    .kinds
                    .iter()
                    .any(|k| k.token().eq_ignore_ascii_case(kind));
                self.open.push((id, hit));
                hit
            }
            CellElementRole::FieldEnd(id) => self
                .open
                .iter()
                .rposition(|(open, _)| *open == id)
                .is_some_and(|i| self.open.remove(i).1),
            _ => false,
        }
    }
}

/// [`Op::UnwrapCellFields`](super::Op::UnwrapCellFields) on one cell; `false` = it holds no such field.
pub(crate) fn unwrap_fields(cell: &mut Cell, kinds: &[CellField]) -> bool {
    let picker = || FieldPicker {
        kinds,
        open: Vec::new(),
    };
    // The same markers twice: the bytes to copy back, and the inlines that model them.
    let (mut in_source, mut in_runs) = (picker(), picker());
    let mut changed = false;
    for b in &mut cell.blocks {
        let Block::Paragraph(p) = b else { continue };
        if p.cell_source.as_ref().is_some_and(|s| s.nested) {
            continue;
        }
        let mut hit = false;
        if let Some(src) = p.cell_source.as_mut() {
            src.elements.retain(|e| {
                let pick = in_source.picks(&e.name, e.role);
                hit |= pick;
                !pick
            });
        }
        for run in &mut p.runs {
            run.content.retain(|i| {
                if matches!(i, Inline::Text(_)) {
                    return true;
                }
                let (name, role) = element_of_inline(i);
                let pick = in_runs.picks(&name, role);
                hit |= pick;
                !pick
            });
        }
        if hit {
            p.dirty.mark();
            changed = true;
        }
    }
    changed
}

/// Whether editing this paragraph's text has to look after anything besides characters. A nested table does
/// not count: it is a block of the cell on its own and stays in place whatever the text becomes.
fn holds_more_than_lines(p: &Paragraph) -> bool {
    let text_break = |i: &Inline| matches!(i, Inline::Text(t) if t.contains('\n'));
    p.cell_source
        .as_ref()
        .is_some_and(|s| s.nested || s.elements.iter().any(|e| e.role != CellElementRole::Table))
        || p.runs
            .iter()
            .flat_map(|r| &r.content)
            .any(|i| !matches!(i, Inline::Text(_)) || text_break(i))
}

/// The paragraph's text, one entry per character position.
fn chars_of(p: &Paragraph) -> Vec<char> {
    let text: String = p.runs.iter().map(run_text).collect();
    text.chars().collect()
}

fn blank(text: &[char]) -> bool {
    text.iter().all(|c| c.is_whitespace())
}

/// Something visible with text on both sides of it inside `[start, end)`.
fn parts_text(e: &CellElement, text: &[char], start: usize, end: usize) -> bool {
    e.role == CellElementRole::Object
        && start < e.at
        && e.at < end
        && !blank(&text[start..e.at])
        && !blank(&text[e.at..end])
}

/// Move `elems` for the replacement of characters `[start, end)` by `inserted` characters. Elements before
/// or at `start` stay, those at or after `end` shift. One in between goes to the side whose replaced text was
/// blank — before the new text by default; when neither was, a visible one is refused: the new text would
/// have to choose a side. Inserting (`start == end`) at an empty field goes INSIDE it. Order is preserved.
/// `text` = the paragraph or line being changed.
fn move_elements(
    elems: &mut [Elem],
    text: &[char],
    start: usize,
    end: usize,
    inserted: usize,
) -> std::result::Result<(), String> {
    if start == end {
        let inside_field = elems.windows(2).position(|w| {
            w[0].el.at == start
                && w[1].el.at == start
                && matches!((w[0].el.role, w[1].el.role),
                    (CellElementRole::FieldBegin(a), CellElementRole::FieldEnd(b)) if a == b)
        });
        for (i, e) in elems.iter_mut().enumerate() {
            if e.el.at > start || inside_field.is_some_and(|f| e.el.at == start && i > f) {
                e.el.at += inserted;
            }
        }
        return Ok(());
    }
    for e in elems {
        if e.el.at >= end {
            e.el.at = e.el.at - (end - start) + inserted;
        } else if e.el.at > start {
            let after = !blank(&text[start..e.el.at]) && blank(&text[e.el.at..end]);
            if inserted > 0 && parts_text(&e.el, text, start, end) {
                return Err(e.el.name.clone());
            }
            e.el.at = if after { start + inserted } else { start };
        }
    }
    Ok(())
}

/// Common prefix and (non-overlapping) common suffix lengths.
fn common_ends<A, B>(a: &[A], b: &[B], eq: impl Fn(&A, &B) -> bool) -> (usize, usize) {
    let max = a.len().min(b.len());
    let head = (0..max).take_while(|&i| eq(&a[i], &b[i])).count();
    let tail = (0..max - head)
        .take_while(|&i| eq(&a[a.len() - 1 - i], &b[b.len() - 1 - i]))
        .count();
    (head, tail)
}

/// The run list for `segs` with `elems` (sorted by `at`) between them: one run per piece of text, one per
/// element — the shape the HWPX parser reads back from what the writer writes.
fn build_runs(segs: Vec<Seg>, elems: &[Elem], empty_shape: usize) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut next = elems.iter().peekable();
    let element_run = |e: &Elem| Run {
        char_shape: e.shape,
        char_ref: e.el.char_ref.clone(),
        content: std::iter::once(Inline::Text(String::new()))
            .chain(e.inlines.iter().cloned())
            .collect(),
    };
    let mut pos = 0usize;
    for seg in segs {
        let mut rest: Vec<char> = seg.text.chars().collect();
        while !rest.is_empty() {
            while let Some(e) = next.next_if(|e| e.el.at <= pos) {
                out.push(element_run(e));
            }
            let cut = next
                .peek()
                .map_or(rest.len(), |e| (e.el.at - pos).min(rest.len()));
            let tail = rest.split_off(cut);
            pos += rest.len();
            out.push(Run {
                char_shape: seg.shape,
                char_ref: seg.char_ref.clone(),
                content: vec![Inline::Text(rest.into_iter().collect())],
            });
            rest = tail;
        }
    }
    out.extend(next.map(element_run));
    if out.is_empty() {
        out.push(Run {
            char_shape: empty_shape,
            content: vec![Inline::Text(String::new())],
            ..Default::default()
        });
    }
    out
}

/// `old` with new runs: its place in the source XML, its shape and its page-number controls stay.
pub(crate) fn rewritten(old: &Paragraph, runs: Vec<Run>, elements: Vec<CellElement>) -> Paragraph {
    let page_number_marks = old.page_number_marks.clone();
    let Some(src) = &old.cell_source else {
        return Paragraph {
            runs,
            para_shape: old.para_shape,
            page_number_marks,
            dirty: Dirty(true),
            ..Default::default()
        };
    };
    let blank = runs.iter().all(|r| run_text(r).trim().is_empty());
    Paragraph {
        runs,
        para_shape: old.para_shape,
        para_ref: old.para_ref.clone(),
        page_break_before: old.page_break_before,
        column_break_before: old.column_break_before,
        is_table_anchor: blank
            && elements
                .iter()
                .any(|e| matches!(e.role, CellElementRole::Table)),
        page_number_marks,
        cell_source: Some(CellParaSource {
            elements,
            ..src.clone()
        }),
        provenance: old.provenance.clone(),
        dirty: Dirty(true),
        ..Default::default()
    }
}

/// A blank paragraph that is only there to hold a nested table — a parsed one, or a new table's
/// (`new_table_host`), which has no place in the source.
pub(crate) fn is_table_host(p: &Paragraph) -> bool {
    p.runs.iter().all(|r| run_text(r).trim().is_empty())
        && match &p.cell_source {
            Some(s) => {
                !s.elements.is_empty()
                    && s.elements.iter().all(|e| e.role == CellElementRole::Table)
            }
            None => p.is_table_anchor && p.provenance.source == Some(SourceFormat::Hwpx),
        }
}

/// The plain slot rewrite: `old` with the text `new` was built from. (Text given to a blank paragraph that
/// hosts a nested table becomes a paragraph of its own after it — in the host's own line 한/글 would set it
/// beside the table. The host stays: the table still stands in it.)
pub(crate) fn rewrite_slot(old: &Paragraph, new: Paragraph) -> Paragraph {
    if old.cell_source.is_none() {
        return new;
    }
    let (was, is) = (chars_of(old), chars_of(&new));
    let (head, tail) = common_ends(&was, &is, |a, b| a == b);
    let mut elems = elements_of(old);
    match move_elements(
        &mut elems,
        &was,
        head,
        was.len() - tail,
        is.len() - tail - head,
    ) {
        Ok(()) => rewritten(old, new.runs, elems.into_iter().map(|e| e.el).collect()),
        Err(_) => new, // only a cell with nothing but text and tables comes here
    }
}

fn split_lines(paras: &[&Paragraph]) -> Vec<OldLine> {
    let mut out = Vec::new();
    for (para, p) in paras.iter().enumerate() {
        let frozen = p.cell_source.as_ref().is_some_and(|s| s.nested);
        let text: String = p.runs.iter().map(run_text).collect();
        let mut elems = elements_of(p).into_iter().peekable();
        let mut start = 0usize;
        for line in text.split('\n') {
            let text: Vec<char> = line.chars().collect();
            let end = start + text.len();
            let mut own = Vec::new();
            while let Some(mut e) = elems.next_if(|e| e.el.at <= end) {
                e.el.at = e.el.at.saturating_sub(start);
                own.push(e);
            }
            out.push(OldLine {
                para,
                text,
                elems: own,
                frozen,
            });
            start = end + 1;
        }
    }
    out
}

/// Pair the lines of a changed region: `pairs[i]` = the new line that replaces old line `i`. Equal counts
/// pair in order. Otherwise text that is not the cell's own is passed over, and — when there are fewer new
/// lines than old — so are lines holding only elements (a picture's own line), from the end.
fn pair_lines(old: &[OldLine], new: usize) -> Vec<Option<usize>> {
    if old.len() == new {
        return (0..new).map(Some).collect();
    }
    let mut take: Vec<bool> = old.iter().map(|l| !l.frozen).collect();
    let mut over = take.iter().filter(|t| **t).count().saturating_sub(new);
    for (t, line) in take.iter_mut().zip(old).rev() {
        if over > 0 && *t && line.text.is_empty() && !line.elems.is_empty() {
            *t = false;
            over -= 1;
        }
    }
    let mut n = 0..new;
    take.into_iter()
        .map(|t| if t { n.next() } else { None })
        .collect()
}

/// The new block list of a cell whose paragraphs hold more than plain lines, or `None` when they do not
/// (the caller's plain slot-by-slot rewrite applies). `lines` = the new text, one entry per line.
///
/// `para_shape_for(i)` = the paragraph shape line `i` of a new text takes (#642 — the slot rule every fill
/// relies on). It decides here too, except for a paragraph with a line that reads as it did, or when the
/// cell is edited line for line: those keep their own shape. Likewise a forced line break stays one beside a
/// line that stayed, or in a cell edited line for line; otherwise every new line is a paragraph.
pub(crate) fn rewrite_cell(
    cell: &Cell,
    lines: &[Vec<(usize, String)>],
    empty_shape: usize,
    para_shape_for: impl Fn(usize) -> usize,
) -> Result<Option<Vec<Block>>> {
    let slots: Vec<(usize, &Paragraph)> = cell
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| match b {
            Block::Paragraph(p) => Some((i, p)),
            Block::Table(_) => None,
        })
        .collect();
    if !slots.iter().any(|(_, p)| holds_more_than_lines(p)) {
        return Ok(None);
    }
    let paras: Vec<&Paragraph> = slots.iter().map(|(_, p)| *p).collect();
    let mut old = split_lines(&paras);
    let texts: Vec<Vec<char>> = lines
        .iter()
        .map(|segs| segs.iter().flat_map(|(_, t)| t.chars()).collect())
        .collect();
    let (head, tail) = common_ends(&old, &texts, |a, b| a.text == *b);
    let (old_end, new_end) = (old.len() - tail, texts.len() - tail);
    let pairs = pair_lines(&old[head..old_end], new_end - head);
    // New lines beyond the paired ones go after the last paired line (else after the changed region).
    let used = pairs.iter().flatten().count();
    let extra_at = pairs
        .iter()
        .rposition(Option::is_some)
        .map_or(old_end, |i| head + i + 1);

    let refuse = |what: String| Error::Other(format!("invalid target: SetTableCell: {what}"));
    // Line for line the same cell with some lines changed — not another text that happens to be as long.
    let same_count = old.len() == texts.len()
        && old
            .iter()
            .zip(&texts)
            .any(|(o, t)| !t.is_empty() && o.text == *t);
    let new_line = |i: usize| OutLine {
        para: None,
        line: Some(i),
        kept: false,
        segs: lines[i].clone(),
        elems: Vec::new(),
        frozen: false,
    };
    let mut out: Vec<OutLine> = Vec::new();
    for (i, line) in old.iter_mut().enumerate() {
        if i == extra_at {
            out.extend((head + used..new_end).map(new_line));
        }
        let to = if i < head {
            Some(i)
        } else if i >= old_end {
            Some(new_end + (i - old_end))
        } else {
            pairs[i - head].map(|n| head + n)
        };
        let new_text: &[char] = to.map_or(&[], |n| &texts[n]);
        if line.frozen {
            // Passed over it stays; paired, it must read the same.
            if to.is_some() && line.text != new_text {
                return Err(refuse(
                    "text inside a text box or a caption of this cell cannot be edited as cell text"
                        .into(),
                ));
            }
        } else {
            let (p, s) = common_ends(&line.text, new_text, |a, b| a == b);
            move_elements(
                &mut line.elems,
                &line.text,
                p,
                line.text.len() - s,
                new_text.len() - s - p,
            )
            .map_err(|name| {
                refuse(format!(
                    "<{name}> sits inside the text being replaced — change the text on one side of it at a time"
                ))
            })?;
        }
        if line.frozen || to.is_some() || !line.elems.is_empty() {
            out.push(OutLine {
                para: Some(line.para),
                line: to,
                kept: to.is_some() && line.text == new_text,
                segs: to.map(|n| lines[n].clone()).unwrap_or_default(),
                elems: std::mem::take(&mut line.elems),
                frozen: line.frozen,
            });
        }
    }
    if extra_at == old.len() {
        out.extend((head + used..new_end).map(new_line));
    }
    // Which lines share a paragraph. Two lines of one old paragraph still do when one of them stayed, when
    // every line has its old place, or when the paragraph holds elements (they cannot be parted) — and
    // then so does a new line between them.
    let has_elements = |k: usize| out.iter().any(|l| l.para == Some(k) && !l.elems.is_empty());
    let mut joined = vec![false; out.len()]; // with the line before
    let mut last: Option<usize> = None; // the last line that has an old paragraph
    for i in 0..out.len() {
        let Some(k) = out[i].para else { continue };
        if let Some(l) = last.filter(|&l| out[l].para == Some(k)) {
            if same_count || out[l].kept || out[i].kept || out[i].frozen || has_elements(k) {
                joined[l + 1..=i].fill(true);
            }
        }
        last = Some(i);
    }

    // Lines → paragraphs, in place among the cell's other blocks.
    let mut blocks: Vec<Block> = Vec::with_capacity(cell.blocks.len());
    let mut taken = 0usize; // cell.blocks[..taken] are done
    let carry_to = |upto: usize, taken: &mut usize, blocks: &mut Vec<Block>| {
        for b in &cell.blocks[*taken..upto] {
            if matches!(b, Block::Table(_)) {
                blocks.push(b.clone());
            }
        }
        *taken = upto;
    };
    let mut lines = out.into_iter().zip(joined).peekable();
    while let Some((first, _)) = lines.next() {
        let (para, frozen) = (first.para, first.frozen);
        let slot = first.line.map(&para_shape_for);
        let mut own_shape = same_count;
        let mut segs: Vec<Seg> = Vec::new();
        let mut elems: Vec<Elem> = Vec::new();
        let mut len = 0usize;
        let mut line = Some(first);
        while let Some(l) = line {
            own_shape |= l.kept || l.line.is_none();
            for mut e in l.elems {
                e.el.at += len;
                elems.push(e);
            }
            for (shape, text) in l.segs {
                len += text.chars().count();
                match segs.last_mut() {
                    Some(seg) if seg.shape == shape => seg.text.push_str(&text),
                    _ => segs.push(Seg {
                        shape,
                        char_ref: None,
                        text,
                    }),
                }
            }
            line = lines.next_if(|(_, joined)| *joined).map(|(l, _)| l);
            if line.is_some() {
                len += 1;
                match segs.last_mut() {
                    Some(seg) => seg.text.push('\n'),
                    None => segs.push(Seg {
                        shape: empty_shape,
                        char_ref: None,
                        text: "\n".into(),
                    }),
                }
            }
        }
        let runs = build_runs(segs, &elems, empty_shape);
        // A new line, or a further piece of a paragraph already written.
        let Some(k) = para.filter(|&k| slots[k].0 >= taken) else {
            blocks.push(Block::Paragraph(Paragraph {
                runs,
                para_shape: slot.unwrap_or(0),
                dirty: Dirty(true),
                ..Default::default()
            }));
            continue;
        };
        carry_to(slots[k].0, &mut taken, &mut blocks);
        taken += 1;
        if frozen {
            blocks.push(Block::Paragraph(paras[k].clone()));
            continue;
        }
        if is_table_host(paras[k]) && (len > 0 || paras[k].cell_source.is_none()) {
            // See `rewrite_slot`.
            blocks.push(Block::Paragraph(paras[k].clone()));
            if len == 0 {
                continue;
            }
            blocks.push(Block::Paragraph(Paragraph {
                runs,
                para_shape: slot.unwrap_or(paras[k].para_shape),
                dirty: Dirty(true),
                ..Default::default()
            }));
            continue;
        }
        let elements = elems.into_iter().map(|e| e.el).collect();
        let mut p = rewritten(paras[k], runs, elements);
        if let Some(shape) = slot.filter(|_| !own_shape) {
            p.para_shape = shape;
        }
        blocks.push(Block::Paragraph(p));
    }
    carry_to(cell.blocks.len(), &mut taken, &mut blocks);
    Ok(Some(blocks))
}

/// Replace `len` characters at `start` of a cell paragraph's text with `text`, in the format of the
/// character at `start`. Runs elsewhere in the paragraph keep theirs, and so does every element.
pub(crate) fn replace_text(p: &mut Paragraph, start: usize, len: usize, text: &str) -> Result<()> {
    let end = start + len;
    can_replace(p, start, len)?;
    let mut elems = elements_of(p);
    if elems.is_empty() {
        let (r0, b0) = resolve_caret(p, start)?;
        // A caret on a run boundary attaches LEFT; the replaced text starts in the run on its right.
        let (r0, b0) = (r0..p.runs.len())
            .find(|&r| r > r0 && !run_text(&p.runs[r]).is_empty())
            .filter(|_| b0 == run_text(&p.runs[r0]).len())
            .map_or((r0, b0), |r| (r, 0));
        let (r1, b1) = resolve_caret(p, end)?;
        delete_run_range(&mut p.runs, r0, b0, r1, b1);
        let mut t = run_text(&p.runs[r0]);
        t.insert_str(b0, text);
        p.runs[r0].content = vec![Inline::Text(t)];
        p.dirty.mark();
        return Ok(());
    }
    move_elements(&mut elems, &chars_of(p), start, end, text.chars().count())
        .map_err(|name| Error::Other(format!("invalid target: <{name}> sits inside the text")))?;
    let mut segs: Vec<Seg> = Vec::new();
    let mut pos = 0usize;
    let mut text = Some(text.to_string());
    for run in &p.runs {
        let mut kept = String::new();
        for c in run_text(run).chars() {
            if pos == start {
                kept.push_str(&text.take().unwrap_or_default());
            }
            if !(start..end).contains(&pos) {
                kept.push(c);
            }
            pos += 1;
        }
        if !kept.is_empty() {
            segs.push(Seg {
                shape: run.char_shape,
                char_ref: run.char_ref.clone(),
                text: kept,
            });
        }
    }
    let empty_shape = p.runs.first().map_or(0, |r| r.char_shape);
    p.runs = build_runs(segs, &elems, empty_shape);
    if let Some(src) = p.cell_source.as_mut() {
        src.elements = elems.into_iter().map(|e| e.el).collect();
    }
    p.dirty.mark();
    Ok(())
}

/// Whether [`replace_text`] can take this range (the reason, when it cannot).
pub(crate) fn can_replace(p: &Paragraph, start: usize, len: usize) -> Result<()> {
    let text = chars_of(p);
    let total = text.len();
    if len == 0 || start + len > total {
        return Err(Error::Other(format!(
            "text range {start}+{len} is past the paragraph end {total}"
        )));
    }
    if p.cell_source.as_ref().is_some_and(|s| s.nested) {
        return Err(Error::Other(
            "invalid target: text inside a text box or a caption of this cell cannot be edited as cell text"
                .into(),
        ));
    }
    match elements_of(p)
        .into_iter()
        .find(|e| parts_text(&e.el, &text, start, start + len))
    {
        Some(e) => Err(Error::Other(format!(
            "invalid target: <{}> sits inside the text being replaced",
            e.el.name
        ))),
        None => Ok(()),
    }
}

/// Where line `para` of a cell's text starts — a paragraph end and a forced line break both end a line —
/// as `(block index in the cell, characters before it in that paragraph)`.
fn line_at(cell: &Cell, para: usize) -> Option<(usize, usize)> {
    let mut left = para;
    for (i, b) in cell.blocks.iter().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        let text: String = p.runs.iter().map(run_text).collect();
        let mut from = 0usize;
        for line in text.split('\n') {
            if left == 0 {
                return Some((i, from));
            }
            left -= 1;
            from += line.chars().count() + 1;
        }
    }
    None
}

/// The paragraph holding line `para` of a cell's text, and the line's first character in it.
pub(crate) fn line_in(cell: &Cell, para: usize) -> Option<(&Paragraph, usize)> {
    let (i, from) = line_at(cell, para)?;
    match cell.blocks.get(i)? {
        Block::Paragraph(p) => Some((p, from)),
        Block::Table(_) => None,
    }
}

/// [`line_in`], to edit.
pub(crate) fn line_in_mut(cell: &mut Cell, para: usize) -> Option<(&mut Paragraph, usize)> {
    let (i, from) = line_at(cell, para)?;
    match cell.blocks.get_mut(i)? {
        Block::Paragraph(p) => Some((p, from)),
        Block::Table(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cell lifted from a `.hwp` has no source bytes: the fields are inlines only.
    #[test]
    fn unwrapping_works_on_inlines_alone_and_pairs_ends_with_their_own_start() {
        let begin = |id, kind: &str| {
            Inline::FieldBegin(FieldMarker {
                id,
                field_type: kind.into(),
                ..Default::default()
            })
        };
        let text = |t: &str| Inline::Text(t.into());
        let mut cell = Cell {
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    // Two fields of the same id, one inside the other.
                    content: vec![
                        begin(0, "CLICK_HERE"),
                        begin(0, "HYPERLINK"),
                        text("주소"),
                        Inline::FieldEnd(0),
                        text(" 뒤"),
                        Inline::FieldEnd(0),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            })],
            ..Default::default()
        };
        assert!(!unwrap_fields(&mut cell, &[CellField::Formula]));
        assert!(unwrap_fields(&mut cell, &[CellField::Hyperlink]));
        let Block::Paragraph(p) = &cell.blocks[0] else {
            unreachable!()
        };
        let left: Vec<String> = p.runs[0]
            .content
            .iter()
            .map(|i| match i {
                Inline::Text(t) => t.clone(),
                other => element_of_inline(other).0,
            })
            .collect();
        assert_eq!(left, ["fieldBegin:CLICK_HERE", "주소", " 뒤", "fieldEnd"]);
    }
}
