//! Keeps the code block that an SVG is drawn from in the SVG, in the form of `docs/svg-source.md`.
//!
//! No network, no files. Knows no language of diagrams.
//!
//! ```
//! use svg_source::{CodeBlock, source, with_source};
//!
//! let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M10 20h100"/></svg>"#;
//! let block = CodeBlock { info: "mermaid".to_owned(), text: "flowchart LR\n  A --> B\n".to_owned() };
//! let drawn = with_source(svg, &block).expect("an SVG");
//! assert_eq!(source(drawn.as_bytes()), Some(block));
//!
//! let changed = drawn.replace("h100", "h200");
//! assert_eq!(source(changed.as_bytes()), None);
//! ```

use std::borrow::Cow;
use std::ops::Range;

use quick_xml::escape::{escape, resolve_xml_entity};
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::{NsReader, XmlVersion};
use sha2::{Digest, Sha256};

const SVG: &str = "http://www.w3.org/2000/svg";
const NAMESPACE: &str = "https://github.com/zekaizer/atldc/svg-source/1";

/// The code block that an SVG is drawn from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CodeBlock {
    /// The info string, whose first word is the language.
    pub info: String,
    /// The content. Each line ends with a line feed.
    pub text: String,
}

impl CodeBlock {
    /// Empty if there is none.
    pub fn language(&self) -> &str {
        self.info.trim_start().split(|c: char| c == ',' || c.is_whitespace()).next().unwrap_or_default()
    }
}

/// The SVG file `svg` with `source` in place of the one that it has.
///
/// `None` is a file that is no SVG by the rules of XML, or a source that the form cannot hold.
pub fn with_source(svg: &str, source: &CodeBlock) -> Option<String> {
    if !is_valid(source) {
        return None;
    }
    let Root { name, mut inside, is_empty, holders } = scan(svg)?;
    let mut file = svg.to_owned();
    for holder in holders.iter().rev() {
        file.replace_range(holder.place.clone(), "");
    }
    if is_empty {
        file.replace_range(inside - "/>".len()..inside, &format!("></{name}>"));
        inside -= "/".len();
    }
    let digest = digest(&file, inside..inside);
    let info = escape(&source.info).replace('\t', "&#9;").replace('\n', "&#10;");
    let text = escape(&source.text);
    // With the prefix of the root it is in the namespace of the root.
    let holder = format!("{}metadata", name.strip_suffix("svg")?);
    let element = format!("<source xmlns=\"{NAMESPACE}\" info=\"{info}\" digest=\"{digest}\">{text}</source>");
    file.insert_str(inside, &format!("<{holder}>{element}</{holder}>"));
    Some(file)
}

/// The source in an SVG file. There is none if the image has changed since it was drawn.
pub fn source(svg: &[u8]) -> Option<CodeBlock> {
    let svg = str::from_utf8(svg).ok()?;
    let mut holders = scan(svg)?.holders;
    let Holder { place, mut sources } = holders.pop().filter(|_| holders.is_empty())?;
    let (source, written) = sources.pop().filter(|_| sources.is_empty())??;
    let is_same = written.is_none_or(|written| written == digest(svg, place));
    (is_same && is_valid(&source)).then_some(source)
}

fn is_valid(CodeBlock { info, text }: &CodeBlock) -> bool {
    let is_bad = |c| (c < ' ' && !matches!(c, '\t' | '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}');
    !info.trim().is_empty() && !info.contains(is_bad) && !text.contains(is_bad)
}

/// Of the file without `place`.
fn digest(svg: &str, place: Range<usize>) -> String {
    let hash = Sha256::new().chain_update(&svg[..place.start]).chain_update(&svg[place.end..]).finalize();
    hash.iter().fold("sha256:".to_owned(), |digest, byte| digest + &format!("{byte:02x}"))
}

struct Root<'a> {
    /// With its prefix.
    name: &'a str,
    /// Where its start tag ends.
    inside: usize,
    /// Whether that is also its end.
    is_empty: bool,
    /// Its children `<metadata>` that have a source.
    holders: Vec<Holder>,
}

struct Holder {
    place: Range<usize>,
    /// Each with its digest. `None` is one that has no meaning.
    sources: Vec<Option<(CodeBlock, Option<String>)>>,
}

/// `None` is a file that is not well-formed, or whose root is not that of an SVG.
fn scan(svg: &str) -> Option<Root<'_>> {
    let file = svg.strip_prefix('\u{feff}').unwrap_or(svg);
    // The reader takes a second mark off as well, and its positions then are wrong.
    if file.starts_with('\u{feff}') {
        return None;
    }
    let mark = svg.len() - file.len();
    let mut reader = NsReader::from_str(file);
    let place = |reader: &NsReader<&[u8]>| mark + reader.buffer_position() as usize;
    let mut root: Option<Root<'_>> = None;
    // The child of the root that `reader` is in, if it is a `<metadata>`.
    let mut holder: Option<Holder> = None;
    let mut depth = 0;
    loop {
        let start = place(&reader);
        let event = reader.read_event().ok()?;
        let is_empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                let inside = place(&reader);
                // The reader finds an attribute that is there twice only here.
                if tag.attributes().any(|attribute| attribute.is_err()) {
                    return None;
                }
                let (namespace, local) = reader.resolver().resolve_element(tag.name());
                let is = |space, name| namespace == ResolveResult::Bound(Namespace(space)) && local.as_ref() == name;
                let [is_root, is_holder, is_source] = [is(SVG, "svg"), is(SVG, "metadata"), is(NAMESPACE, "source")];
                if depth == 0 {
                    if root.is_some() || !is_root {
                        return None;
                    }
                    let name = &svg[start + 1..][..tag.name().as_ref().len()];
                    root = Some(Root { name, inside, is_empty, holders: Vec::new() });
                } else if depth == 1 && !is_empty && is_holder {
                    holder = Some(Holder { place: start..start, sources: Vec::new() });
                } else if let Some(holder) = holder.as_mut().filter(|_| depth == 2 && is_source) {
                    let text = if is_empty { Some(String::new()) } else { text(&mut reader)? };
                    holder.sources.push(text.and_then(|text| with_attributes(&tag, text)));
                    continue;
                }
                depth += usize::from(!is_empty);
            }
            Event::End(_) => {
                depth -= 1;
                if let Some(mut holder) = holder.take_if(|_| depth == 1).filter(|holder| !holder.sources.is_empty()) {
                    holder.place.end = place(&reader);
                    root.as_mut()?.holders.push(holder);
                }
            }
            Event::Eof => return root.filter(|_| depth == 0),
            Event::Text(text) if depth == 0 && !text.trim_matches([' ', '\t', '\r', '\n']).is_empty() => return None,
            Event::CData(_) | Event::GeneralRef(_) if depth == 0 => return None,
            _ => {}
        }
    }
}

/// The text up to the end of the element. An inner `None` is an element with others in it.
fn text(reader: &mut NsReader<&[u8]>) -> Option<Option<String>> {
    let mut text = Some(String::new());
    let mut depth = 0;
    loop {
        let more = match reader.read_event().ok()? {
            Event::Text(more) => Some(more.xml10_content().into_owned().into()),
            Event::CData(more) => Some(more.xml10_content()),
            Event::GeneralRef(name) => match name.resolve_char_ref().ok()? {
                Some(c) => Some(c.to_string().into()),
                None => resolve_xml_entity(&name).map(Cow::from),
            },
            Event::End(_) if depth == 0 => return Some(text),
            Event::Eof => return None,
            Event::Start(_) => {
                depth += 1;
                None
            }
            Event::End(_) => {
                depth -= 1;
                None
            }
            Event::Empty(_) => None,
            _ => Some(Cow::from("")),
        };
        text = text.zip(more).map(|(text, more)| text + &more);
    }
}

fn with_attributes(tag: &BytesStart<'_>, text: String) -> Option<(CodeBlock, Option<String>)> {
    let value = |name| tag.try_get_attribute(name).ok()?.map(|value| value.normalized_value(XmlVersion::Implicit1_0));
    let info = value("info")?.ok()?.into_owned();
    let digest = value("digest").transpose().ok()?.map(Cow::into_owned);
    Some((CodeBlock { info, text }, digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M10 20h100\"/></svg>";
    const START: &str = "<source xmlns=\"https://github.com/zekaizer/atldc/svg-source/1\"";

    fn new(info: &str, text: &str) -> CodeBlock {
        CodeBlock { info: info.to_owned(), text: text.to_owned() }
    }

    fn read(svg: &str) -> Option<CodeBlock> {
        source(svg.as_bytes())
    }

    /// An SVG with this in its `<metadata>`.
    fn holding(inside: &str) -> String {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><metadata>{inside}</metadata><path/></svg>")
    }

    #[test]
    fn the_example_of_the_format() {
        let document = include_str!("../../../docs/svg-source.md");
        let part = |start: &str, end: &str| {
            let (_, rest) = document.split_once(start).expect("start");
            rest.split_once(end).expect("end").0
        };
        let example = part("```xml\n", "\n```");
        assert_eq!(read(example), Some(new("mermaid", part("```mermaid\n", "```\n"))));
    }

    #[test]
    fn a_source_comes_back_as_it_was() {
        let texts = [
            ("mermaid", "flowchart LR\n  A[\"가 & <b>\"] --> B\n%% <!-- note -->\n"),
            ("latex title=\"a\tb\nc\" 'd' `e` &amp; \\", "$a ]]> b$\n\n\t\\frac{1}{2}  \n"),
            ("a", ""),
            ("a", "\n"),
            ("a", "```\n~~~\n🙂\u{7f}\u{85}\u{2028}\n"),
        ];
        for (info, text) in texts {
            let source = new(info, text);
            let svg = with_source(SVG, &source).expect("SVG");
            assert_eq!(read(&svg).as_ref(), Some(&source), "{svg}");
            assert_eq!(with_source(&svg, &source).as_ref(), Some(&svg), "the same again");
            let other = new("dot", "graph {}\n");
            assert_eq!(with_source(&svg, &other), with_source(SVG, &other), "a new source replaces the old one");
        }
    }

    #[test]
    fn the_rest_of_the_file_stays() {
        let file = "<?xml version='1.0'?>\n<!-- a > b --><s:svg xmlns:s=\"http://www.w3.org/2000/svg\" a='>' >\n\
                    <s:metadata><a/></s:metadata></s:svg>\n";
        let svg = with_source(file, &new("a", "b\n")).expect("SVG");
        let (before, after) = file.split_at(file.find(">\n<s:meta").expect("root") + 1);
        assert!(svg.starts_with(before) && svg.ends_with(after), "{svg}");
        assert_eq!(read(&svg), Some(new("a", "b\n")));
    }

    #[test]
    fn a_changed_image_has_no_source() {
        let svg = with_source(SVG, &new("a", "b\n")).expect("SVG");
        assert!(read(&svg).is_some());
        for changed in [svg.replace("h100", "h101"), svg.clone() + "\n", svg.replace("sha256:", "sha512:")] {
            assert_eq!(read(&changed), None, "{changed}");
        }
    }

    #[test]
    fn what_another_program_can_write() {
        let found = [
            (format!("{START} info=\"a\">b\n</source>"), "b\n"),
            (format!("{START} info='a' other=\"c\"><![CDATA[<b>]]>&#99;&amp;\r\n<!-- d --></source><e/>"), "<b>c&\n"),
            ("<x:source xmlns:x=\"https://github.com/zekaizer/atldc/svg-source/1\" info=\"&#97;\"/>".to_owned(), ""),
        ];
        for (inside, text) in found {
            assert_eq!(read(&holding(&inside)), Some(new("a", text)), "{inside}");
        }
        let one = format!("{START} info=\"a\">b\n</source>");
        let none = [
            format!("{START}>b</source>"),
            format!("{START} info=\" \">b</source>"),
            format!("{START} info=\"a\">b<i/></source>"),
            format!("{START} info=\"a\">b&c;</source>"),
            format!("{START} info=\"a\">b&#13;</source>"),
            format!("{START} info=\"a&#13;\">b</source>"),
            one.replace("source/1", "source/2"),
            one.replace(" xmlns=", " xmlns:a="),
            format!("<g>{one}</g>"),
            format!("{one}{one}"),
            format!("{one}</metadata><metadata>{one}"),
            format!("</metadata><g><metadata>{one}</metadata></g><metadata>"),
        ];
        for inside in none {
            assert_eq!(read(&holding(&inside)), None, "{inside}");
        }
        assert_eq!(read(&holding(&one).replace("2000/svg", "2000/other")), None);
        assert_eq!(read(&holding(&one).replace("<path/></svg>", "<path></svg>")), None);
        assert_eq!(source(b"\x89PNG\r\n\x1a\n"), None);
    }

    #[test]
    fn what_can_have_no_source() {
        for (info, text) in [("a", "\u{1b}[0m\n"), ("a", "b\r\n"), ("a\u{0}", "b\n"), ("a", "\u{ffff}\n"), (" ", "b\n")]
        {
            assert_eq!(with_source(SVG, &new(info, text)), None, "{info:?} {text:?}");
        }
        let svg = with_source(SVG, &new("a", "b\n")).expect("SVG");
        assert_eq!(read(&svg.replace("info=", "info=\"c\" info=")), None);
        for svg in ["", "<svg/>", "<svg xmlns=\"http://www.w3.org/2000/svg\">", "<html></html>"]
            .map(str::to_owned)
            .into_iter()
            .chain(["a", "&amp;", "<![CDATA[]]>", "\u{feff}\u{feff}"].map(|outside| format!("{outside}{SVG}")))
            .chain([format!("{SVG}a"), SVG.replace("<path", "<path d=\"\"")])
        {
            assert_eq!(with_source(&svg, &new("a", "b\n")), None, "{svg}");
        }
    }

    #[test]
    fn every_form_of_the_root() {
        for root in
            ["<svg xmlns=\"NS\" width=\"1\"/>", "<svg:svg xmlns:svg=\"NS\"/>", "<svg:svg xmlns:svg=\"NS\"></svg:svg>"]
        {
            for mark in ["", "\u{feff}", "\u{feff}<?xml version=\"1.0\"?>\n"] {
                let file = format!("{mark}{}", root.replace("NS", super::SVG));
                let svg = with_source(&file, &new("a", "b\n")).expect("SVG");
                assert!(svg.starts_with(mark), "{svg}");
                assert_eq!(read(&svg), Some(new("a", "b\n")), "{svg}");
            }
        }
    }
}
