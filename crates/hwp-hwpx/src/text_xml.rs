//! #691 — a paragraph's text as the content of `<hp:t>`.
//!
//! OWPML writes four characters as elements: a forced line break, a tab, the fixed-width blank (고정폭 빈칸)
//! and the non-breaking blank (묶음 빈칸). The reader turns each into ONE character (`\n` · `\t` · U+3000 ·
//! U+00A0; the `.hwp` readers use U+2007 for the fixed-width blank), so writing text back means turning those
//! characters into elements again — with the bytes the original paragraph had wherever the text there did
//! not change (a tab carries its width and leader).

/// The tab element for a tab nobody measured. 한/글 recomputes the width when it lays the line out.
const NEW_TAB: &str = r#"<hp:tab width="4000" leader="0" type="1"/>"#;

/// The characters that have an element form.
fn is_special(c: char) -> bool {
    matches!(c, '\n' | '\t' | '\u{A0}' | '\u{2007}' | '\u{3000}')
}

/// How the original paragraph wrote one character.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form<'a> {
    /// As this element.
    Element(&'a str),
    /// As the character itself.
    Literal,
}

/// Read the characters of a paragraph's own text from its XML, each with its form. `pieces` are the
/// stretches of the paragraph outside its non-text elements, in order.
fn read_original<'a>(pieces: &[&'a str]) -> Vec<(char, Form<'a>)> {
    let mut out = Vec::new();
    let mut in_t = false;
    for piece in pieces {
        let mut rest = *piece;
        while !rest.is_empty() {
            let Some(lt) = rest.find('<') else {
                push_literal(rest, in_t, &mut out);
                break;
            };
            push_literal(&rest[..lt], in_t, &mut out);
            let Some(gt) = rest[lt..].find('>').map(|i| lt + i + 1) else {
                break;
            };
            let tag = &rest[lt..gt];
            rest = &rest[gt..];
            let closed = tag.ends_with("/>");
            match tag_name(tag) {
                "t" if !closed => in_t = !tag.starts_with("</"),
                "lineBreak" if closed => out.push(('\n', Form::Element(tag))),
                "tab" if closed => out.push(('\t', Form::Element(tag))),
                "nbSpace" if closed => out.push(('\u{A0}', Form::Element(tag))),
                "fwSpace" if closed => out.push(('\u{3000}', Form::Element(tag))),
                _ => {}
            }
        }
    }
    out
}

fn push_literal<'a>(text: &str, in_t: bool, out: &mut Vec<(char, Form<'a>)>) {
    if in_t && !text.is_empty() {
        let text = quick_xml::escape::unescape(text).unwrap_or_default();
        out.extend(text.chars().map(|c| (c, Form::Literal)));
    }
}

/// `<hp:tab …/>` → `tab` (closing tags too).
fn tag_name(tag: &str) -> &str {
    let name = tag.trim_start_matches(['<', '/']);
    let end = name
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(name.len());
    name[..end].rsplit(':').next().unwrap_or("")
}

/// Writes the text of ONE paragraph, piece by piece in order.
pub(crate) struct TextWriter<'a> {
    /// The form of each special character of the new text, in order (`None` = it is new).
    forms: std::vec::IntoIter<Option<Form<'a>>>,
    /// An unmarked U+3000 is the reader's fixed-width blank, not a full-width space the author typed.
    ideographic_is_element: bool,
}

impl<'a> TextWriter<'a> {
    /// Text with no original to follow. `ideographic_is_element`: see [`wide_blank_is_element`].
    pub(crate) fn fresh(ideographic_is_element: bool) -> Self {
        TextWriter {
            forms: Vec::new().into_iter(),
            ideographic_is_element,
        }
    }

    /// `text` = the paragraph's whole new text; `pieces` = its original XML (see [`read_original`]). Characters
    /// of the unchanged beginning and end keep their form; in between, a special character takes the form of
    /// the next original one of its kind.
    pub(crate) fn following(pieces: &[&'a str], text: &str, ideographic_is_element: bool) -> Self {
        if !text.contains(is_special) {
            return Self::fresh(ideographic_is_element);
        }
        let old = read_original(pieces);
        let new: Vec<char> = text.chars().collect();
        let max = old.len().min(new.len());
        let head = (0..max).take_while(|&i| old[i].0 == new[i]).count();
        let tail = (0..max - head)
            .take_while(|&i| old[old.len() - 1 - i].0 == new[new.len() - 1 - i])
            .count();
        let (old_end, new_end) = (old.len() - tail, new.len() - tail);
        let mut next = head;
        let forms: Vec<Option<Form<'a>>> = new
            .iter()
            .enumerate()
            .filter(|(_, c)| is_special(**c))
            .map(|(i, c)| {
                if i < head {
                    Some(old[i].1)
                } else if i >= new_end {
                    Some(old[old_end + (i - new_end)].1)
                } else {
                    let at = (next..old_end).find(|&k| old[k].0 == *c)?;
                    next = at + 1;
                    Some(old[at].1)
                }
            })
            .collect();
        let wide = |f: fn(&Form) -> bool| old.iter().any(|(c, form)| *c == '\u{3000}' && f(form));
        let (element, literal) = (
            wide(|f| matches!(f, Form::Element(_))),
            wide(|f| *f == Form::Literal),
        );
        TextWriter {
            forms: forms.into_iter(),
            ideographic_is_element: if element || literal {
                element && !literal
            } else {
                ideographic_is_element
            },
        }
    }

    /// The next stretch of the paragraph's text as `<hp:t>` content.
    pub(crate) fn xml(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 16);
        for c in text.chars() {
            if !is_special(c) {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    _ => out.push(c),
                }
                continue;
            }
            let form = self.forms.next().flatten();
            match (c, form) {
                (_, Some(Form::Element(bytes))) => out.push_str(bytes),
                // A raw line feed or tab inside `<hp:t>` is not text 한/글 lays out as such.
                ('\n', _) => out.push_str("<hp:lineBreak/>"),
                ('\t', _) => out.push_str(NEW_TAB),
                (_, Some(Form::Literal)) => out.push(c),
                ('\u{A0}', None) => out.push_str("<hp:nbSpace/>"),
                ('\u{3000}', None) if !self.ideographic_is_element => out.push(c),
                _ => out.push_str("<hp:fwSpace/>"),
            }
        }
        out
    }
}

/// Whether U+3000 in this document's text stands for `<hp:fwSpace/>`: the original has the element and no
/// full-width space written as a character. (Text that kept its place follows its own original instead.)
pub(crate) fn wide_blank_is_element<'a>(sections: impl Iterator<Item = &'a [u8]>) -> bool {
    let mut element = false;
    for xml in sections {
        let xml = String::from_utf8_lossy(xml);
        if xml.contains('\u{3000}') {
            return false;
        }
        element |= xml.contains("<hp:fwSpace");
    }
    element
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(original: &str, text: &str) -> String {
        TextWriter::following(&[original], text, false).xml(text)
    }

    #[test]
    fn kept_text_keeps_the_original_bytes() {
        let tab = r#"<hp:tab width="21196" leader="3" type="2"/>"#;
        let xml = format!(
            "<hp:run><hp:t>목차{tab}3<hp:lineBreak/>가<hp:fwSpace/>나&amp;</hp:t></hp:run>"
        );
        let text = "목차\t3\n가\u{3000}나&";
        assert_eq!(
            write(&xml, text),
            format!("목차{tab}3<hp:lineBreak/>가<hp:fwSpace/>나&amp;")
        );
        // Changed on both sides of it.
        assert_eq!(
            write(&xml, "차례\t4\n다"),
            format!("차례{tab}4<hp:lineBreak/>다")
        );
    }

    #[test]
    fn new_characters_become_elements() {
        assert_eq!(
            write(
                "<hp:run><hp:t>가</hp:t></hp:run>",
                "가\n나\t다\u{A0}라\u{2007}마"
            ),
            format!("가<hp:lineBreak/>나{NEW_TAB}다<hp:nbSpace/>라<hp:fwSpace/>마")
        );
    }

    /// A full-width space the author typed is a character of its own, not the fixed-width blank.
    #[test]
    fn a_typed_full_width_space_stays_a_character() {
        assert_eq!(
            write("<hp:t>가\u{3000}나</hp:t>", "가\u{3000}나다"),
            "가\u{3000}나다"
        );
        assert_eq!(write("<hp:t>가</hp:t>", "가\u{3000}"), "가\u{3000}");
        // Both in one paragraph: each keeps its own form.
        assert_eq!(
            write(
                "<hp:t>가\u{3000}나<hp:fwSpace/>다</hp:t>",
                "가\u{3000}나\u{3000}다라"
            ),
            "가\u{3000}나<hp:fwSpace/>다라"
        );
        assert!(wide_blank_is_element([&b"<hp:fwSpace/>"[..]].into_iter()));
        let both = "<hp:fwSpace/><hp:t>\u{3000}</hp:t>";
        assert!(!wide_blank_is_element([both.as_bytes()].into_iter()));
    }

    /// The pieces around an element are one text; the element's own is not part of it.
    #[test]
    fn pieces_continue_inside_hp_t() {
        let w = &mut TextWriter::following(
            &[
                "<hp:run><hp:t>가<hp:nbSpace/>",
                "나<hp:tab width=\"7\"/></hp:t></hp:run>",
            ],
            "가\u{A0}나\t",
            false,
        );
        assert_eq!(w.xml("가\u{A0}"), "가<hp:nbSpace/>");
        assert_eq!(w.xml("나\t"), "나<hp:tab width=\"7\"/>");
    }
}
