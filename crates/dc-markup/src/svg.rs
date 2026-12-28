//! Turns SVG into files that a browser shows as images.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::iter::once;
use std::rc::Rc;

use quick_xml::escape::{escape, resolve_html5_entity, resolve_xml_entity, unescape_with};
use quick_xml::events::Event;
use quick_xml::{Error, Reader};

use crate::model::length;
use crate::raster;
use crate::source::{CodeBlock, source, with_source};
use crate::theme::Images;

const SVG: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";

/// The ending and the media type.
const FILE: (&str, &str) = ("svg", "image/svg+xml");

const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// FNV-1a. The same content has the same hash in every version.
pub fn hash(content: &[u8]) -> u64 {
    content
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// What stands after the hash in the names that `Body` gives to its images.
const ENDS: [&str; 8] = ["svg", "png", "jpg", "gif", "webp", "bmp", "drawio.svg", "drawio.png"];

/// The names in `text` that have the form of those that `Body` gives to its images.
pub fn own_images(text: &str) -> BTreeSet<String> {
    let name = |(at, _): (usize, &str)| {
        let (_, rest) = text[at + 1..].split_at_checked(16).filter(|(hash, _)| is_hash(hash))?;
        let rest = rest.strip_prefix('.')?;
        let mut ends = ENDS.iter().filter_map(|known| rest.strip_prefix(known));
        let after = ends.find(|after| !after.starts_with(char::is_alphanumeric))?;
        let start = text[..at].trim_end_matches(is_in_stem).len();
        (start < at).then(|| text[start..text.len() - after.len()].to_owned())
    };
    text.match_indices('-').filter_map(name).collect()
}

/// Whether `text` is what `Drawing` puts at the end of the stem of a name.
pub fn is_hash(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether the stem of a name can have `c`: no server and no URL changes it. Jira takes no others in the name of an image
/// than digits of ASCII and letters that Java has in one `char`.
pub fn is_in_stem(c: char) -> bool {
    c.is_ascii_digit() || "-_".contains(c) || c.is_alphabetic() && !c.is_numeric() && c <= '\u{ffff}'
}

/// How many times larger the file of a drawing with a source is than the drawing is meant to be shown. A browser copies an
/// image in the size of its file, whatever its size on the page.
const SCALE: f64 = 2.0;

/// An image as a file of its own.
pub struct Drawing {
    pub name: String,
    pub media_type: &'static str,
    pub content: Vec<u8>,
    /// The same for the same content in every version.
    pub hash: u64,
    /// The width and the height that the image is made for. `None` is a file that does not say them.
    pub size: Option<(f64, f64)>,
    pub title: String,
    /// What the image does not show.
    pub lost: Vec<&'static str>,
}

impl Drawing {
    /// What the image needs as its width in a body where the Markdown gives it none.
    pub fn width(&self, limits: Option<Images>) -> Option<u32> {
        let (own, _) = self.size?;
        let width = self.size.zip(limits).map_or(own, |(size, limits)| limits.width(size));
        // Without a width a server shows an SVG in the size of its own choice.
        (width < own || self.media_type == FILE.1).then(|| width.ceil() as u32)
    }

    /// `None` is what a browser does not take for an SVG document. `stem` is the start of the name.
    ///
    /// Adds the namespaces that HTML has no need for, and writes entities that only HTML knows as characters. All else
    /// stays as it is.
    pub fn new(text: &str, stem: &str) -> Option<Drawing> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        // The reader takes a second mark off as well, and its positions then are wrong.
        if !text.chars().all(is_xml) || text.starts_with('\u{feff}') {
            return None;
        }
        let mut reader = Reader::from_str(text);
        reader.config_mut().check_comments = true;
        let mut document = Document::default();
        let mut content = String::new();
        let mut has_doctype = false;
        // Where the attributes of the root start in `content`.
        let mut root = None;
        loop {
            let start = reader.buffer_position() as usize;
            let event = reader.read_event().ok()?;
            let source = &text[start..reader.buffer_position() as usize];
            let outside = document.open.is_empty();
            match event {
                Event::Eof if outside => break,
                Event::Decl(declaration) if start == 0 => {
                    declaration.version().ok()?;
                }
                Event::DocType(_) if root.is_none() && !has_doctype && source.starts_with("<!DOCTYPE") => {
                    has_doctype = true;
                    document.entities = entities(source);
                }
                Event::PI(instruction) if is_name(instruction.target()) => {
                    document.external |= instruction.target() == "xml-stylesheet";
                }
                Event::Comment(_) => {}
                Event::Start(_) | Event::Empty(_) if !outside || root.is_none() => {
                    let is_empty = matches!(event, Event::Empty(_));
                    let name = document.element(source, is_empty)?;
                    root.get_or_insert(content.len() + 1 + name.len());
                }
                Event::End(_) => document.end(),
                Event::Text(_) if outside && source.trim_matches(SPACE).is_empty() => {}
                Event::Text(_) if !outside && !source.contains("]]>") => document.text(source),
                Event::CData(data) if !outside => document.text(&data),
                Event::GeneralRef(_) if !outside => {
                    let text = document.resolve(source)?;
                    document.text(&text);
                }
                _ => return None,
            }
            content += &document.without_html_entities(source);
        }
        let namespaces = [(document.no_namespace, "xmlns", SVG), (document.no_xlink, "xmlns:xlink", XLINK)];
        let missing = namespaces.iter().filter(|(is_missing, ..)| *is_missing);
        content.insert_str(root?, &missing.map(|(_, name, url)| format!(" {name}=\"{url}\"")).collect::<String>());
        // As `enlarged` makes it.
        let is_large =
            |(width, height)| document.width == Some(width * SCALE) && document.height == Some(height * SCALE);
        let meant = document.view_box.filter(|view_box| is_large(*view_box) && source(content.as_bytes()).is_some());
        let size = meant.unwrap_or_else(|| document.size());
        let lost = [(document.external, "SVG external reference"), (document.html_in_svg, "HTML without xmlns in SVG")];
        Some(Drawing {
            size: Some(size),
            title: document.title.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "),
            lost: lost.iter().filter(|(is_lost, _)| *is_lost).map(|(_, what)| *what).collect(),
            ..Drawing::file(content.into_bytes(), stem, FILE)
        })
    }

    /// `svg` is what `block` looks like, and gets it as its source.
    pub fn of_code(svg: &str, block: &CodeBlock, stem: &str) -> Option<Drawing> {
        let Drawing { content, .. } = Drawing::new(svg, stem)?;
        let svg = str::from_utf8(&content).ok()?;
        let large = enlarged(svg);
        Drawing::new(&with_source(large.as_deref().unwrap_or(svg), block)?, stem)
    }

    /// The image that a file has, whatever its name. `None` is a file that is none.
    pub fn from_file(content: &[u8], stem: &str) -> Option<Drawing> {
        let text = || Drawing::new(str::from_utf8(content).ok()?, stem);
        Drawing::raster(content, stem).or_else(text)
    }

    /// `None` is what `kind` does not know.
    fn raster(content: &[u8], stem: &str) -> Option<Drawing> {
        let size = raster::size(content);
        Some(Drawing { size, ..Drawing::file(content.to_owned(), stem, raster::kind(content)?) })
    }

    fn file(content: Vec<u8>, stem: &str, (ending, media_type): (&str, &'static str)) -> Drawing {
        let hash = hash(&content);
        let name = format!("{stem}-{hash:016x}.{ending}");
        Drawing { name, media_type, content, hash, size: None, title: String::new(), lost: Vec::new() }
    }

    /// The image in a `data:` URL, if it has one. An inner `None` is an SVG that `new` has no drawing for.
    pub fn from_data(url: &str) -> Option<Option<Drawing>> {
        let (scheme, rest) = url.split_once(':')?;
        let (head, data) = rest.split_once(',').unwrap_or((rest, ""));
        let mut parts = head.split(';').map(str::trim);
        let is_svg = parts.next().is_some_and(|kind| kind.eq_ignore_ascii_case("image/svg+xml"));
        if !scheme.eq_ignore_ascii_case("data") {
            return None;
        }
        let bytes = percent_decoded(data);
        let bytes =
            if parts.any(|part| part.eq_ignore_ascii_case("base64")) { from_base64(&bytes) } else { Some(bytes) };
        if !is_svg {
            return Drawing::raster(&bytes?, "image").map(Some);
        }
        let text = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
        Some(text.and_then(|text| Drawing::new(&text, "image")))
    }
}

/// The width and the height of a `viewBox`.
fn view_box(value: &str) -> Option<(f64, f64)> {
    let mut parts = value.split([',', ' ', '\t', '\r', '\n']).filter(|part| !part.is_empty()).skip(2);
    Some((length(parts.next()?)?, length(parts.next()?)?))
}

/// `svg` at `SCALE` times its size. `None` is one whose size is not that of its `viewBox`, as nothing would say how large it
/// is meant to be.
fn enlarged(svg: &str) -> Option<String> {
    let mut reader = Reader::from_str(svg);
    let (start, is_empty) = loop {
        let start = reader.buffer_position() as usize;
        match reader.read_event().ok()? {
            Event::Start(_) => break (start, false),
            Event::Empty(_) => break (start, true),
            Event::Eof => return None,
            _ => {}
        }
    };
    let end = reader.buffer_position() as usize - if is_empty { "/>" } else { ">" }.len();
    let start = start + svg[start..end].find(SPACE)?;
    let attributes = attributes(&svg[start..end])?;
    let value = |name: &str| attributes.iter().find(|(known, _)| *known == name).map(|(_, value)| *value);
    let (width, height) = view_box(value("viewBox")?)?;
    let is_other = |name, own| value(name).and_then(length).is_some_and(|length| length != own);
    if is_other("width", width) || is_other("height", height) {
        return None;
    }
    let mut tag = String::new();
    for (name, value) in attributes.iter().filter(|(name, _)| !matches!(*name, "width" | "height")) {
        let quote = if value.contains('"') { '\'' } else { '"' };
        tag += &format!(" {name}={quote}{value}{quote}");
    }
    tag += &format!(" width=\"{}\" height=\"{}\"", width * SCALE, height * SCALE);
    Some([&svg[..start], &tag, &svg[end..]].concat())
}

/// Whether a file with this content is attached when the Markdown shows it.
pub fn is_image(content: &[u8]) -> bool {
    Drawing::from_file(content, "").is_some()
}

/// What the tags of a document say so far.
#[derive(Default)]
struct Document<'a> {
    /// What the document itself declares.
    entities: HashMap<&'a str, &'a str>,
    open: Vec<Element<'a>>,
    /// How many of the open elements declare a prefix.
    prefixes: HashMap<&'a str, usize>,
    width: Option<f64>,
    height: Option<f64>,
    /// The width and the height of the `viewBox`.
    view_box: Option<(f64, f64)>,
    title: Option<String>,
    no_namespace: bool,
    no_xlink: bool,
    external: bool,
    html_in_svg: bool,
}

struct Element<'a> {
    name: &'a str,
    prefixes: Vec<&'a str>,
    is_title: bool,
}

impl<'a> Document<'a> {
    /// Reads the start of an element and returns its name.
    fn element(&mut self, tag: &'a str, is_empty: bool) -> Option<&'a str> {
        let inner = tag.strip_prefix('<')?.strip_suffix(if is_empty { "/>" } else { ">" })?;
        let (name, rest) = inner.split_at(inner.find(SPACE).unwrap_or(inner.len()));
        let written = attributes(rest)?;
        let mut values = HashMap::new();
        for (attribute, value) in &written {
            if values.insert(*attribute, self.resolve(value)?).is_some() {
                return None;
            }
        }
        let prefixes: Vec<_> = written.iter().filter_map(|(name, _)| name.strip_prefix("xmlns:")).collect();
        for prefix in &prefixes {
            *self.prefixes.entry(prefix).or_default() += 1;
        }
        for (prefix, _) in once(name).chain(written.iter().map(|(name, _)| *name)).filter_map(|n| n.split_once(':')) {
            match prefix {
                "xml" | "xmlns" => {}
                _ if self.prefixes.get(prefix).is_some_and(|count| *count > 0) => {}
                "xlink" => self.no_xlink = true,
                _ => return None,
            }
        }
        let (prefix, local) = name.split_once(':').map_or((None, name), |(prefix, local)| (Some(prefix), local));
        if !is_name(name) {
            return None;
        }

        let namespace = |prefix: &str| values.iter().find(|(name, _)| name.strip_prefix("xmlns:") == Some(prefix));
        match self.open.last() {
            None => {
                let namespace = prefix.map_or(values.get("xmlns"), |prefix| namespace(prefix).map(|(_, url)| url));
                self.no_namespace = namespace.is_none();
                if local != "svg" || namespace.is_some_and(|url| url != SVG) {
                    return None;
                }
                [self.width, self.height] = ["width", "height"].map(|name| length(values.get(name)?));
                self.view_box = values.get("viewBox").and_then(|value| view_box(value));
            }
            // HTML knows its own elements there without a namespace, but XML takes them for unknown ones of SVG.
            Some(parent) if parent.name == "foreignObject" && name != "svg" && prefix.is_none() => {
                self.html_in_svg |= !values.contains_key("xmlns");
            }
            Some(_) => {}
        }
        for (name, value) in &values {
            let local = name.split_once(':').map_or(*name, |(_, local)| local);
            let is_url = matches!(local, "href" | "src" | "srcset" | "data" | "poster") && !name.starts_with("xmlns:");
            self.external |= (is_url && is_external(value)) || has_external_url(value);
        }

        let is_title = self.open.len() == 1 && local == "title" && self.title.is_none();
        if is_title {
            self.title = Some(String::new());
        }
        self.open.push(Element { name, prefixes, is_title });
        if is_empty {
            self.end();
        }
        Some(name)
    }

    /// As a browser has it for an image, which has 300 to 150 pixels if nothing says more.
    fn size(&self) -> (f64, f64) {
        let width = self.width.or(self.view_box.map(|(width, _)| width)).unwrap_or(300.0);
        let height = match (self.width, self.height, self.view_box) {
            (Some(_), Some(height), _) | (_, Some(height), None) => height,
            (_, _, Some((of_width, of_height))) => width * of_height / of_width,
            (_, None, None) => 150.0,
        };
        (width, height)
    }

    fn end(&mut self) {
        for prefix in self.open.pop().into_iter().flat_map(|element| element.prefixes) {
            *self.prefixes.entry(prefix).or_default() -= 1;
        }
    }

    fn text(&mut self, text: &str) {
        if self.open.get(1).is_some_and(|element| element.is_title) {
            self.title.get_or_insert_default().push_str(text);
        }
        if self.open.last().is_some_and(|element| element.name.rsplit(':').next() == Some("style")) {
            self.external |= text.contains("@import") || has_external_url(text);
        }
    }

    /// `text` with its entities as characters. `None` is one that no one knows.
    fn resolve<'t>(&self, text: &'t str) -> Option<Cow<'t, str>> {
        let known = |name: &str| {
            resolve_xml_entity(name).or_else(|| self.entities.get(name).copied()).or_else(|| resolve_html5_entity(name))
        };
        unescape_with(text, known).ok().filter(|text| text.chars().all(is_xml))
    }

    fn without_html_entities<'t>(&self, source: &'t str) -> Cow<'t, str> {
        let mut parts = source.split('&');
        let first = parts.next().unwrap_or_default();
        if first.len() == source.len() {
            return Cow::Borrowed(source);
        }
        let mut text = first.to_owned();
        for part in parts {
            let html = part.split_once(';').and_then(|(name, rest)| {
                let is_xml = resolve_xml_entity(name).is_some() || self.entities.contains_key(name);
                resolve_html5_entity(name).filter(|_| !is_xml).map(|character| (escape(character), rest))
            });
            match html {
                Some((character, rest)) => text.extend([&*character, rest]),
                None => text.extend(["&", part]),
            }
        }
        Cow::Owned(text)
    }
}

/// The entities that a `<!DOCTYPE …>` declares.
fn entities(doctype: &str) -> HashMap<&str, &str> {
    let declarations = doctype.split("<!ENTITY").skip(1).filter_map(|declaration| {
        let (name, rest) = declaration.trim_start_matches(SPACE).split_once(SPACE)?;
        let rest = rest.trim_start_matches(SPACE);
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, _) = rest[1..].split_once(quote)?;
        // Many uses of a long value would add up to far more than the document. None of a namespace is this long.
        Some((name, if value.len() > 100 { "" } else { value }))
    });
    // The first declaration of a name counts.
    declarations.fold(HashMap::new(), |mut entities, (name, value)| {
        entities.entry(name).or_insert(value);
        entities
    })
}

/// The names and values as they are written. `None` is what XML does not allow.
fn attributes(mut rest: &str) -> Option<Vec<(&str, &str)>> {
    let mut attributes = Vec::new();
    loop {
        let start = rest.trim_start_matches(SPACE);
        if start.is_empty() {
            return Some(attributes);
        }
        let (name, after) = start.split_once('=')?;
        let name = name.trim_end_matches(SPACE);
        let after = after.trim_start_matches(SPACE);
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = after[1..].split_once(quote)?;
        if start.len() == rest.len() || !is_name(name) || value.contains('<') {
            return None;
        }
        attributes.push((name, value));
        rest = after;
    }
}

fn is_name(name: &str) -> bool {
    name.splitn(2, ':').all(|part| {
        part.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && part.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c))
    })
}

fn is_xml(c: char) -> bool {
    (c >= ' ' || SPACE.contains(&c)) && !matches!(c, '\u{fffe}' | '\u{ffff}')
}

/// An image cannot load anything, and its links do nothing.
fn is_external(url: &str) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    !url.is_empty() && !url.starts_with('#') && !url.starts_with("data:")
}

fn has_external_url(css: &str) -> bool {
    css.to_ascii_lowercase()
        .split("url(")
        .skip(1)
        .any(|url| is_external(url.trim_start_matches([' ', '\t', '\n', '"', '\''])))
}

/// What is no escape stays as it is.
pub fn percent_decoded(text: &str) -> Vec<u8> {
    let mut parts = text.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let digits = part.get(..2).filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()));
        match digits.and_then(|digits| u8::from_str_radix(digits, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                bytes.extend(&part.as_bytes()[2..]);
            }
            None => {
                bytes.push(b'%');
                bytes.extend(part.as_bytes());
            }
        }
    }
    bytes
}

fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let (mut held, mut bits) = (0_u32, 0);
    for c in text.iter().filter(|c| !c.is_ascii_whitespace() && **c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    Some(bytes)
}

/// Where Markdown has a tag `<svg …>` as raw HTML.
pub struct Start {
    pub place: usize,
    /// How many quotes it is in.
    pub quotes: usize,
    pub in_cell: bool,
}

/// An SVG that Markdown has as raw HTML.
pub struct Cut {
    pub drawing: Rc<Drawing>,
    pub source: String,
}

/// Takes SVG out of Markdown, and leaves the mark `<{mark}{number of the cut}:>` in its place.
///
/// The parser of Markdown would read the text in an SVG as Markdown, and end the SVG at a blank line.
pub fn cut(markdown: &str, mut starts: Vec<Start>, mark: &str, cuts: &mut Vec<Cut>) -> String {
    starts.sort_by_key(|start| (start.quotes, start.place));
    let mut found: Vec<(usize, usize, Cut)> = Vec::new();
    for starts in starts.chunk_by(|a, b| a.quotes == b.quotes) {
        let quote = Quote::new(markdown, starts[0].quotes);
        let mut ends = HashMap::new();
        let (mut scanned, mut done, mut cell_end) = (0, 0, 0);
        // A tag or a comment that does not end has all of the text read, so only a few of them may be tried.
        let mut unfinished = 0;
        for start in starts {
            let place = quote.place_of(start.place);
            if place < done {
                continue;
            }
            if place >= scanned {
                if unfinished == 16 {
                    break;
                }
                let (more, length, is_unfinished) = svg_ends(&quote.text[place..]);
                ends.extend(more.into_iter().map(|(start, end)| (place + start, place + end)));
                scanned = place + length;
                unfinished += usize::from(is_unfinished);
            }
            let Some(&end) = ends.get(&place) else { continue };
            let source_end = quote.source_of(end);
            if start.in_cell && start.place >= cell_end {
                cell_end = start.place + cell_length(&markdown[start.place..]);
            }
            if start.in_cell && source_end > cell_end {
                continue;
            }
            done = end;
            let source = &quote.text[place..end];
            let source = if start.in_cell { source.replace("\\|", "|") } else { source.to_owned() };
            // An SVG that an earlier reading did not see can have a mark of that one inside.
            if !source.contains(mark)
                && let Some(drawing) = Drawing::new(&source, "image")
            {
                found.push((start.place, source_end, Cut { drawing: Rc::new(drawing), source }));
            }
        }
    }
    found.sort_by_key(|(start, ..)| *start);
    let (mut text, mut done) = (String::new(), 0);
    for (start, end, cut) in found {
        if start >= done {
            text += &format!("{}<{mark}{}:>", &markdown[done..start], cuts.len());
            cuts.push(cut);
            done = end;
        }
    }
    text + &markdown[done..]
}

/// Up to the `|` or the line break that ends the cell of a table.
fn cell_length(text: &str) -> usize {
    let mut is_escaped = false;
    let ends = |c| {
        let ends = c == '\n' || (c == '|' && !is_escaped);
        is_escaped = c == '\\' && !is_escaped;
        ends
    };
    text.find(ends).unwrap_or(text.len())
}

/// Where the elements `svg` that start in `xml` end, up to the end of the first element or to an error. With how far that
/// is, and whether something there does not end.
///
/// An `svg` with text of its own is left out: `<svg>` and `</svg>` then are words in a text, which would not show.
fn svg_ends(xml: &str) -> (HashMap<usize, usize>, usize, bool) {
    struct Open {
        start: usize,
        is_svg: bool,
        has_text: bool,
    }
    let mut reader = Reader::from_str(xml);
    reader.config_mut().allow_dangling_amp = true;
    let mut ends = HashMap::new();
    let mut open: Vec<Open> = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(Error::Syntax(_)) => return (ends, reader.error_position() as usize, true),
            Err(_) => return (ends, reader.buffer_position() as usize, false),
        };
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(tag) => open.push(Open { start, is_svg: tag.name().as_ref() == "svg", has_text: false }),
            Event::Empty(tag) if tag.name().as_ref() == "svg" => {
                ends.insert(start, end);
            }
            Event::End(_) => {
                if let Some(Open { start, is_svg: true, has_text: false }) = open.pop() {
                    ends.insert(start, end);
                }
            }
            Event::Text(_) | Event::GeneralRef(_) => {
                if let Some(element) = open.last_mut() {
                    element.has_text |= !xml[start..end].trim().is_empty();
                }
            }
            Event::Eof => return (ends, xml.len(), false),
            _ => {}
        }
        if open.is_empty() {
            return (ends, end, false);
        }
    }
}

/// Markdown without the marks `>` of quotes at the start of its lines.
struct Quote<'a> {
    text: Cow<'a, str>,
    /// For each line, where it starts in `text` and where that is in the source.
    lines: Vec<(usize, usize)>,
}

impl<'a> Quote<'a> {
    fn new(source: &'a str, quotes: usize) -> Quote<'a> {
        if quotes == 0 {
            return Quote { text: Cow::Borrowed(source), lines: vec![(0, 0)] };
        }
        let (mut text, mut lines, mut place) = (String::new(), Vec::new(), 0);
        for line in source.split_inclusive('\n') {
            let mut rest = line;
            for _ in 0..quotes {
                match rest.trim_start_matches([' ', '\t']).strip_prefix('>') {
                    Some(quoted) => rest = quoted,
                    None => break,
                }
            }
            if rest.len() < line.len() {
                rest = rest.strip_prefix(' ').unwrap_or(rest);
            }
            place += line.len();
            lines.push((text.len(), place - rest.len()));
            text += rest;
        }
        Quote { text: Cow::Owned(text), lines }
    }

    fn place_of(&self, place: usize) -> usize {
        let line = self.lines.partition_point(|(_, start)| *start <= place).saturating_sub(1);
        self.lines[line].0 + place - self.lines[line].1
    }

    /// `end` is that of something with a length.
    fn source_of(&self, end: usize) -> usize {
        let line = self.lines.partition_point(|(start, _)| *start < end).saturating_sub(1);
        self.lines[line].1 + end - self.lines[line].0
    }
}
