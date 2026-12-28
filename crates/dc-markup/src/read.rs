use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::take;
use std::ops::{Deref, Range};

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_html5_entity;
use quick_xml::events::{BytesStart, Event};
use url::Url;
use url::form_urlencoded::byte_serialize;

use crate::diagram::Diagrams;
use crate::markdown::{
    Line, Part, Piece, Role, Shape, document, fence, heading_names, item, join, like_anchors, line, note, other_sign,
    quote, table,
};
use crate::model::{Align, Kind, Macro, Style, USER_KEY, is_user, pixels};
use crate::origin::{Origin, Span};
use crate::parse::{in_anchor, is_notation};
use crate::theme::stored;
use crate::{Converted, Files, Lost, Macros, Theme, Users};

/// The Markdown of a Confluence page. An error is a body that is not well-formed, nested too deep or with too large tables.
///
/// `markdown_to_storage` gives the same text and formats again: a character of the text has a backslash only where it would
/// be a part of Markdown. What this cannot keep is in `lost`.
///
/// `base` is the URL of the server. `space` is that of the page: a link that names none means this one.
///
/// An image that is alone in a paragraph, and whose file has the code block that it is drawn from, is that code block. So
/// is a macro in `macros` where Markdown can have a block.
///
/// The look that `theme` gives is not in `lost`.
pub fn storage_to_markdown(
    storage: &str,
    base: &Url,
    space: &str,
    file: Files<'_>,
    macros: &Macros,
    users: Users<'_>,
    theme: &Theme,
) -> Result<Converted, String> {
    outline(storage, base, space, file, macros, users, theme).map(|outline| outline.converted)
}

/// A Markdown text with where it is from.
pub struct Outline {
    pub converted: Converted,
    /// Of each block. The footnotes at the end are one.
    pub origins: Vec<Origin>,
    /// Those of this page that the body refers to.
    pub attachments: HashSet<String>,
    /// The names of the anchors that the text shows as `{#name}`.
    pub anchors: HashSet<String>,
    /// What is lost if every `{#name}` of these is an anchor.
    pub lost: Lost,
    /// The macros that the text has in their notation, and whether they have a body.
    pub macros: Vec<(Macro, bool)>,
}

/// As `storage_to_markdown`.
pub fn outline(
    storage: &str,
    base: &Url,
    space: &str,
    file: Files<'_>,
    macros: &Macros,
    users: Users<'_>,
    theme: &Theme,
) -> Result<Outline, String> {
    let nodes = parse(storage)?;
    let new = || Writer {
        base,
        space,
        file,
        files: HashMap::new(),
        shown: BTreeSet::new(),
        users,
        mentioned: BTreeSet::new(),
        noted: Vec::new(),
        diagrams: Diagrams::new(file, theme.images),
        macros,
        theme,
        names: HashMap::new(),
        headings: Vec::new(),
        anchors: HashMap::new(),
        like_anchors: HashMap::new(),
        targets: HashSet::new(),
        notes: 0,
        around: Vec::new(),
        in_code: false,
        levels: 0,
        role: Role::Paragraph,
        place: "",
        alignment: None,
        free_cells: MOST_CELLS,
        has_too_many_cells: false,
        lost: Lost::default(),
    };
    let mut writer = new();
    let (mut text, mut origins) = writer.page(&nodes);
    // A link can go to a heading below it, so the first reading finds the names for the second.
    if !writer.targets.is_empty() && !writer.headings.is_empty() {
        writer = Writer { names: names(&writer.headings, &writer.anchors, &writer.targets), ..new() };
        (text, origins) = writer.page(&nodes);
    }
    if writer.has_too_many_cells {
        return Err(format!("the tables have more than {MOST_CELLS} cells"));
    }
    let Writer { shown, mentioned, noted, diagrams, anchors, like_anchors, targets, mut lost, .. } = writer;
    origins.iter().for_each(|origin| lost.extend(origin.all_lost()));
    let mut unlinked = lost.clone();
    let count = |names: &HashMap<String, usize>, name: &String| names.get(name).copied().unwrap_or_default();
    for (name, macros) in &anchors {
        let kept = if targets.contains(name) { count(&like_anchors, name) } else { 0 };
        (kept..*macros).for_each(|_| lost.add("anchor"));
    }
    for name in &targets {
        let new = count(&anchors, name)..count(&like_anchors, name);
        new.for_each(|_| lost.add("text like an anchor"));
    }
    for (name, macros) in &anchors {
        (*macros..count(&like_anchors, name)).for_each(|_| unlinked.add("text like an anchor"));
    }
    let mut attachments = HashSet::new();
    collect_attachments(&nodes, &mut attachments);
    let converted = Converted { text, lost, files: shown, as_code: diagrams.names, users: mentioned };
    Ok(Outline {
        converted,
        origins,
        attachments,
        anchors: anchors.into_keys().collect(),
        lost: unlinked,
        macros: noted,
    })
}

fn below(base: &Url, path: &[&str]) -> Url {
    let mut url = base.clone();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop_if_empty().extend(path);
    }
    url
}

enum Node {
    Text(Text),
    Element(Element),
}

impl Node {
    fn place(&self) -> &Range<usize> {
        match self {
            Node::Text(text) => &text.place,
            Node::Element(element) => &element.place,
        }
    }
}

struct Text {
    text: String,
    /// In the body, as the bytes of it.
    place: Range<usize>,
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

#[derive(Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
    /// In the body, as the bytes of it.
    place: Range<usize>,
    /// What is between its tags. `None` is an element of one tag.
    inside: Option<Range<usize>>,
}

impl Element {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|element| element.name == name)
    }

    /// The one that has all of its content.
    fn only_child(&self) -> Option<&Element> {
        let mut shown = self.children.iter().filter(|node| !is_blank(node));
        match (shown.next(), shown.next()) {
            (Some(Node::Element(only)), None) => Some(only),
            _ => None,
        }
    }

    /// Where its content starts, if it can have one.
    fn start(&self) -> Option<usize> {
        self.inside.as_ref().map(|inside| inside.start)
    }

    /// All text inside, with its white space.
    fn text(&self) -> String {
        self.children
            .iter()
            .map(|node| match node {
                Node::Text(text) => text.to_string(),
                Node::Element(element) => element.text(),
            })
            .collect()
    }

    /// The name of the macro that this is.
    fn macro_name(&self) -> Option<&str> {
        matches!(self.name.as_str(), "ac:structured-macro" | "ac:macro")
            .then(|| self.attribute("ac:name").unwrap_or_default())
    }

    /// The older form of a macro has an element of its own for the parameter without a name.
    fn parameters(&self) -> impl Iterator<Item = &Element> {
        self.elements().filter(|child| matches!(child.name.as_str(), "ac:parameter" | "ac:default-parameter"))
    }

    fn parameter(&self, name: &str) -> Option<&Element> {
        self.parameters().find(|parameter| parameter.attribute("ac:name").unwrap_or_default() == name)
    }

    /// The parameters of a macro in the notation, if that can have all of them.
    fn notation(&self, name: &str) -> Option<Macro> {
        let text = |(key, parameter): (&str, &Element)| Some((key.to_owned(), parameter.only_text()?));
        let parameters = self.shown_parameters().map(text).collect::<Option<_>>()?;
        Some(Macro { name: name.to_owned(), parameters }).filter(is_notation)
    }

    /// `None` is an element with others in it.
    fn only_text(&self) -> Option<String> {
        self.elements().next().is_none().then(|| self.text())
    }

    /// The key and the element of each. The server drops an empty one without a key when somebody writes the page.
    fn shown_parameters(&self) -> impl Iterator<Item = (&str, &Element)> {
        self.parameters()
            .map(|p| (p.attribute("ac:name").unwrap_or_default(), p))
            .filter(|(key, p)| !key.is_empty() || !p.children.is_empty())
    }

    /// What a box or code shows above its body.
    fn title(&self) -> Option<&Element> {
        let unnamed = || self.parameter("").filter(|_| self.macro_name() == Some("expand"));
        self.parameter("title").or_else(unnamed)
    }

    /// The anchor that this links to, if it is on the same page.
    fn anchor_here(&self) -> Option<&str> {
        let is_here = self.name == "ac:link" && !self.elements().any(|child| child.name.starts_with("ri:"));
        self.attribute("ac:anchor").filter(|_| is_here)
    }
}

/// Far more than an editor makes, and few enough for the stack.
const DEEPEST: usize = 200;

/// With more levels around it, the parser takes the sign of a list for text.
const DEEPEST_LIST: usize = 100;

/// Of all tables of a page, with the empty cells that spans and short rows make. Far more than a page has text for, and
/// few enough for the memory.
const MOST_CELLS: usize = 1_000_000;

/// As in `Writer::place`.
const IN_CELL: &str = "a table cell";

fn parse(storage: &str) -> Result<Vec<Node>, String> {
    // The reader takes the mark of the byte order off and does not count it.
    let mark = if storage.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
    let mut reader = Reader::from_str(storage);
    let mut open = vec![Element::default()];
    loop {
        let start = mark + reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let place = start..mark + reader.buffer_position() as usize;
        let text = |text: String| Node::Text(Text { text, place: place.clone() });
        let closed = match event {
            Event::Start(tag) if open.len() > DEEPEST => {
                return Err(format!("<{}> is nested too deeply", tag.name().as_ref()));
            }
            Event::Start(tag) => {
                open.push(Element { inside: Some(place.end..place.end), ..element(&tag, place)? });
                continue;
            }
            Event::Empty(tag) => Node::Element(element(&tag, place)?),
            Event::End(_) => {
                let mut element = open.pop().unwrap_or_default();
                element.place.end = place.end;
                element.inside = element.inside.map(|inside| inside.start..place.start);
                Node::Element(element)
            }
            Event::Text(content) => text(content.xml10_content().into_owned()),
            Event::CData(content) => text(content.xml10_content().into_owned()),
            Event::GeneralRef(entity) => {
                let name = entity.xml10_content();
                let known = match entity.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(character) => Some(character.to_string()),
                    None => resolve_html5_entity(&name).map(str::to_owned),
                };
                text(known.ok_or_else(|| format!("unknown entity &{name};"))?)
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => continue,
        };
        if let Some(parent) = open.last_mut() {
            parent.children.push(closed);
        }
    }
    match (open.pop(), open.is_empty()) {
        (Some(root), true) => Ok(root.children),
        (last, _) => Err(format!("<{}> is not closed", last.unwrap_or_default().name)),
    }
}

fn element(tag: &BytesStart<'_>, place: Range<usize>) -> Result<Element, String> {
    let mut attributes = Vec::new();
    for attribute in tag.attributes() {
        let attribute = attribute.map_err(|e| e.to_string())?;
        let value = attribute.normalized_value_with(XmlVersion::Implicit1_0, 1, resolve_html5_entity);
        attributes.push((attribute.key.as_ref().to_owned(), value.map_err(|e| e.to_string())?.into_owned()));
    }
    Ok(Element { name: tag.name().as_ref().to_owned(), attributes, children: Vec::new(), place, inside: None })
}

/// Where the parameters of a macro are in its element.
pub struct MacroPlaces {
    pub parameters: Vec<ParameterPlace>,
    /// Where the first one goes. `None` is a macro of one tag.
    pub start: Option<usize>,
}

pub struct ParameterPlace {
    /// Can be empty.
    pub key: String,
    /// All of it.
    pub place: Range<usize>,
    /// What is between its tags. `None` is one of one tag.
    pub inside: Option<Range<usize>>,
    /// `None` is one with elements in it.
    pub text: Option<String>,
}

impl MacroPlaces {
    /// `None` is a text or another element.
    pub fn of(element: &str) -> Option<Self> {
        let nodes = parse(element).ok()?;
        let [Node::Element(element)] = &nodes[..] else { return None };
        element.macro_name()?;
        let of = |(key, parameter): (&str, &Element)| ParameterPlace {
            key: key.to_owned(),
            place: parameter.place.clone(),
            inside: parameter.inside.clone(),
            text: parameter.only_text(),
        };
        Some(MacroPlaces { parameters: element.shown_parameters().map(of).collect(), start: element.start() })
    }
}

fn is_blank(node: &Node) -> bool {
    matches!(node, Node::Text(text) if text.trim().is_empty())
}

fn is_empty(node: &Node) -> bool {
    match node {
        Node::Text(_) => is_blank(node),
        Node::Element(element) => {
            matches!(element.name.as_str(), "ac:link-body" | "ac:plain-text-link-body")
                && element.children.iter().all(is_blank)
        }
    }
}

/// Of what is in a row, without the white space around it.
fn place_of(nodes: &[Node]) -> Option<Range<usize>> {
    let mut shown = nodes.iter().filter(|node| !is_blank(node));
    let first = shown.next()?;
    Some(first.place().start..shown.next_back().unwrap_or(first).place().end)
}

fn is_block(node: &Node) -> bool {
    let Node::Element(element) = node else { return false };
    if let Some(name) = element.macro_name() {
        return is_code(name)
            || is_box(name)
            || element.child("ac:rich-text-body").or(element.child("ac:plain-text-body")).is_some();
    }
    match element.name.as_str() {
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "pre" | "hr" | "blockquote" | "table"
        | "dl" | "dt" | "dd" | "center" | "caption" | "ac:task-list" | "ac:layout" => true,
        "a" | "ac:link" | "ac:image" | "ac:placeholder" => false,
        _ => element.children.iter().any(is_block),
    }
}

/// Whether the server makes the text of an element that is a part of a line.
fn is_drawn(node: &Node) -> bool {
    let Node::Element(element) = node else { return false };
    let is_macro = element.macro_name().is_some() && !is_block(node);
    is_macro || matches!(element.name.as_str(), "ac:link" | "ac:emoticon" | "time")
}

/// A page, a file, a user or another thing that a link, an image or a parameter names.
fn is_resource(node: &Node) -> bool {
    matches!(node, Node::Element(element) if element.name.starts_with("ri:"))
}

/// The macros that Markdown has as code.
fn is_code(name: &str) -> bool {
    matches!(name, "code" | "noformat")
}

/// The macros that `markdown_to_storage` makes from callouts.
fn is_box(name: &str) -> bool {
    Kind::of_macro(name).is_some()
}

fn has_code(name: &str) -> bool {
    matches!(name, "code" | "samp" | "kbd" | "tt")
}

fn style(name: &str) -> Option<Style> {
    match name {
        "strong" | "b" => Some(Style::Strong),
        "em" | "i" => Some(Style::Emphasis),
        "del" | "s" | "strike" => Some(Style::Deleted),
        "u" | "ins" => Some(Style::Underlined),
        "sub" => Some(Style::Subscript),
        "sup" => Some(Style::Superscript),
        "small" => Some(Style::Small),
        "mark" => Some(Style::Marked),
        _ => None,
    }
}

/// How the text of an element is aligned.
fn alignment(element: &Element) -> Option<Align> {
    match text_align(element)? {
        "left" | "start" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" | "end" => Some(Align::Right),
        _ => None,
    }
}

fn text_align(element: &Element) -> Option<&str> {
    match element.name.as_str() {
        "center" => Some("center"),
        _ => property(element, "text-align").or(element.attribute("align")).map(str::trim),
    }
}

fn property<'e>(element: &'e Element, name: &str) -> Option<&'e str> {
    let mut properties = element.attribute("style")?.split(';').filter_map(|rule| rule.split_once(':'));
    properties.find(|(known, _)| known.trim().eq_ignore_ascii_case(name)).map(|(_, value)| value)
}

struct Writer<'a, 'f> {
    base: &'a Url,
    space: &'a str,
    file: Files<'f>,
    /// The names of the attachments that have a file, by the URL of that.
    files: HashMap<String, String>,
    /// Those of `files` that the text shows as images.
    shown: BTreeSet<String>,
    users: Users<'a>,
    /// The names in the mentions of the text.
    mentioned: BTreeSet<String>,
    /// As in `Outline`.
    noted: Vec<(Macro, bool)>,
    diagrams: Diagrams<'f>,
    macros: &'a Macros,
    theme: &'a Theme,
    /// How links in Markdown name the headings, by the anchors that Confluence gives them.
    names: HashMap<String, String>,
    /// What the headings say, with `{#name}` for each anchor.
    headings: Vec<String>,
    /// How often there is an anchor macro of each name.
    anchors: HashMap<String, usize>,
    /// How often `{#name}` is in the Markdown, also for a macro.
    like_anchors: HashMap<String, usize>,
    /// The names in the links to this page.
    targets: HashSet<String>,
    /// How many footnotes there are.
    notes: usize,
    /// The styles of the elements around the block.
    around: Vec<Style>,
    in_code: bool,
    /// How many documents, quotes, lists and items are around the block.
    levels: usize,
    /// What a paragraph is that comes first among its blocks.
    role: Role,
    /// Where a block has only one line.
    place: &'static str,
    /// The alignment of the table cell.
    alignment: Option<Align>,
    /// How many cells more the tables can have.
    free_cells: usize,
    /// If so, what was written is not complete.
    has_too_many_cells: bool,
    lost: Lost,
}

impl Writer<'_, '_> {
    fn page(&mut self, nodes: &[Node]) -> (String, Vec<Origin>) {
        let all = nodes;
        let (nodes, notes) = notes(nodes).unwrap_or((nodes, Vec::new()));
        self.notes = notes.len();
        let mut parts = self.blocks(nodes, Role::Paragraph);
        let mut origins = Vec::from_iter(parts.iter_mut().map(|part| take(&mut part.origin)));
        let mut lost = Lost::default();
        for (note, number) in notes.iter().zip(1..) {
            let inside = self.blocks(&note.children, Role::Paragraph);
            inside.iter().for_each(|part| lost.extend(part.origin.all_lost()));
            parts.push(self::note(number, &inside));
        }
        if !notes.is_empty()
            && let Some(place) = place_of(&all[nodes.len()..])
        {
            origins.push(Origin { lost, ..Origin::of(&place) });
        }
        (document(&parts), origins)
    }

    fn blocks(&mut self, nodes: &[Node], role: Role) -> Vec<Part> {
        let mut parts = Vec::new();
        self.add_to(&mut parts, nodes, role);
        parts
    }

    fn add_to(&mut self, parts: &mut Vec<Part>, nodes: &[Node], role: Role) {
        let before = (self.role, self.levels);
        self.role = role;
        self.levels += if matches!(role, Role::Item | Role::Task) { 2 } else { 1 };
        self.add(parts, nodes);
        (self.role, self.levels) = before;
    }

    fn add(&mut self, parts: &mut Vec<Part>, nodes: &[Node]) {
        // Each block takes what is lost of it, so between two of them this is empty.
        let mut outside = take(&mut self.lost);
        let mut line = self.new_line();
        let mut start = 0;
        for (i, node) in nodes.iter().enumerate() {
            match node {
                Node::Element(element) if is_block(node) => {
                    let done = std::mem::replace(&mut line, self.new_line());
                    self.end_paragraph(parts, done, place_of(&nodes[start..i]));
                    outside.extend(take(&mut self.lost));
                    self.block(parts, element);
                    outside.extend(take(&mut self.lost));
                    start = i + 1;
                }
                _ => self.inline(&mut line, node),
            }
        }
        self.end_paragraph(parts, line, place_of(&nodes[start..]));
        self.lost.extend(outside);
    }

    /// `place` is that of the line. It takes what is lost since the last block.
    fn end_paragraph(&mut self, parts: &mut Vec<Part>, mut line: Line, place: Option<Range<usize>>) {
        let before = parts.len();
        let spans = take(&mut line.spans);
        self.push_line(parts, line);
        if let Some(part) = parts.get_mut(before) {
            let place = place.unwrap_or_default();
            let line = Some(place.clone());
            part.origin = Origin { line, spans, lost: take(&mut self.lost), ..Origin::of(&place) };
        }
    }

    fn push_line(&mut self, parts: &mut Vec<Part>, line: Line) {
        let pieces = finish(line);
        if let [Piece::Image { alt, title, width, target }] = &pieces[..]
            && let Some(name) = self.files.get(target)
            && let Some(text) = self.diagrams.code(name, [alt, title], *width, &mut self.lost)
        {
            parts.push(Part::new(Shape::Code, text));
        } else if !pieces.is_empty() {
            let role = if parts.is_empty() { self.role } else { Role::Paragraph };
            parts.push(Part::new(Shape::Paragraph, self.written(&pieces, role)));
        }
    }

    fn written(&mut self, pieces: &[Piece], role: Role) -> String {
        for piece in pieces {
            if let Piece::Text(text) | Piece::Url(text) = piece {
                for name in like_anchors(text) {
                    *self.like_anchors.entry(name.to_owned()).or_default() += 1;
                }
            }
            if let Piece::Image { target, .. } = piece {
                self.shown.extend(self.files.get(target).cloned());
            }
        }
        line(pieces, role, if self.notes > 0 { "^" } else { "" })
    }

    fn new_line(&self) -> Line {
        let mut line = Line::default();
        self.around.iter().for_each(|style| line.start(*style));
        line
    }

    fn block(&mut self, parts: &mut Vec<Part>, element: &Element) {
        let start = parts.len();
        if let Some(name) = element.macro_name() {
            return self.macro_block(parts, element, name);
        }
        self.note(element);
        let shell = take(&mut self.lost);
        let children = &element.children;
        let whole = Origin::of(&element.place);
        match element.name.as_str() {
            name @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                let level = name[1..].parse().unwrap_or(1);
                let mut line = self.new_line();
                self.heading(parts, &mut line, level, children);
                let spans = take(&mut line.spans);
                self.end_heading(parts, line, level);
                match &mut parts[start..] {
                    [part] if matches!(part.shape, Shape::Heading) => {
                        let line = element.inside.clone();
                        part.origin = Origin { line, spans, lost: take(&mut self.lost), shell, ..whole }
                    }
                    parts => self.bind(parts, element, shell),
                }
            }
            "ul" | "ol" | "ac:task-list" => {
                self.lost = shell;
                self.list(parts, element);
            }
            "pre" => {
                let mut code = String::new();
                self.code_text(&mut code, children);
                let origin = Origin { lost: take(&mut self.lost), shell, ..whole };
                parts.push(Part { origin, ..code_block("", &code) });
            }
            "hr" => {
                let origin = Origin { shell, ..whole };
                parts.push(Part { origin, ..Part::new(Shape::Rule, "---".to_owned()) });
            }
            "blockquote" => {
                let mut inside = self.blocks(children, Role::Quote);
                if !inside.is_empty() {
                    let text = quote(&join(&inside, false));
                    let inner = inside.iter_mut().map(|part| take(&mut part.origin)).collect();
                    let origin = Origin { inner, start: element.start(), shell, ..whole };
                    parts.push(Part { origin, ..Part::new(Shape::Quote, text) });
                }
            }
            "table" => {
                self.lost = shell;
                self.table(parts, element);
            }
            name => {
                let (around, in_code) = (self.around.len(), self.in_code);
                self.around.extend(self.styles(element));
                self.in_code |= has_code(name);
                self.add(parts, children);
                self.in_code = in_code;
                self.around.truncate(around);
                match &mut parts[start..] {
                    // Without its only block the element is nothing. The cells of a layout stay.
                    [part] if part.origin.places.len() == 1 && !name.starts_with("ac:layout") => {
                        part.origin.places = whole.places;
                        part.origin.after = whole.after;
                        part.origin.shell.extend(shell);
                    }
                    _ => self.lost.extend(shell),
                }
            }
        }
    }

    /// Makes one of what is from one element, and takes what is lost.
    fn bind(&mut self, parts: &mut [Part], element: &Element, shell: Lost) {
        let Some((last, before)) = parts.split_last_mut() else { return self.lost.extend(shell) };
        for part in before {
            part.origin.places = Vec::new();
            part.origin.after = element.place.end;
            part.origin.is_bound = true;
        }
        last.origin.places = vec![element.place.clone()];
        last.origin.after = element.place.end;
        last.origin.shell.extend(shell);
        last.origin.shell.extend(take(&mut self.lost));
    }

    /// Confluence stores blocks in headings too. Those that are more than a line of text go between two headings.
    fn heading(&mut self, parts: &mut Vec<Part>, line: &mut Line, level: usize, nodes: &[Node]) {
        for node in nodes {
            let element = match node {
                Node::Element(element) if is_block(node) => element,
                _ => {
                    self.inline(line, node);
                    continue;
                }
            };
            match element.name.as_str() {
                "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "ul"
                | "ol"
                | "ac:task-list"
                | "pre"
                | "hr"
                | "blockquote"
                | "table"
                | "ac:structured-macro"
                | "ac:macro" => {
                    let done = std::mem::replace(line, self.new_line());
                    self.end_heading(parts, done, level);
                    self.block(parts, element);
                }
                name => {
                    let (styles, around, in_code) = (self.styles(element), self.around.len(), self.in_code);
                    self.note(element);
                    line.apart();
                    styles.iter().for_each(|style| line.start(*style));
                    self.around.extend(&styles);
                    self.in_code |= has_code(name);
                    self.heading(parts, line, level, &element.children);
                    self.in_code = in_code;
                    self.around.truncate(around);
                    styles.iter().for_each(|_| line.end());
                    line.apart();
                }
            }
        }
    }

    fn end_heading(&mut self, parts: &mut Vec<Part>, line: Line, level: usize) {
        let pieces = finish(line);
        if !pieces.is_empty() {
            self.headings.push(plain(&pieces));
            let text = format!("{} {}", "#".repeat(level), self.written(&pieces, Role::Heading));
            parts.push(Part::new(Shape::Heading, text));
        }
    }

    fn list(&mut self, parts: &mut Vec<Part>, list: &Element) {
        let is_item =
            |node: &Node| matches!(node, Node::Element(child) if matches!(child.name.as_str(), "li" | "ac:task"));
        // Text or a list right inside a list belongs to the item before it.
        let start = list.children.iter().position(is_item).unwrap_or(list.children.len());
        let (outside, children) = list.children.split_at(start);
        self.add(parts, outside);
        let is_ordered = list.name == "ol";
        let first = first_number(list);
        let mut sign = if is_ordered { '.' } else { '-' };
        // Whether the list before goes on, and is tight.
        let mut before = None;
        // Two lists in a row would be one, unless their signs differ.
        if let Some(Part { shape: Shape::List { sign: known, next, is_tight, .. }, .. }) = parts.last()
            && next.is_some() == is_ordered
        {
            before = (*next == Some(first)).then_some(*is_tight);
            sign = match known {
                known if before.is_some() => *known,
                known => other_sign(*known),
            };
        }
        let mut number = first;
        let mut items: Vec<(String, Vec<Part>)> = Vec::new();
        let mut origins: Vec<Origin> = Vec::new();
        let shell = take(&mut self.lost);
        let mut paragraphs = Vec::new();
        for node in children {
            let child = match node {
                Node::Element(child) if is_item(node) => child,
                _ => {
                    if let (Some((_, item)), Some(origin)) = (items.last_mut(), origins.last_mut()) {
                        self.add_to(item, std::slice::from_ref(node), Role::Item);
                        origin.shell.extend(take(&mut self.lost));
                        if !is_blank(node) {
                            origin.after = node.place().end;
                            origin.places[0].end = origin.after;
                        }
                    }
                    continue;
                }
            };
            self.note(child);
            let mut origin = Origin::of(&child.place);
            let mut marker = if is_ordered { format!("{number}{sign}") } else { sign.to_string() };
            let mut body = child;
            if child.name == "ac:task" {
                marker += &format!(" {}", checkbox(child));
                origin.state = child.child("ac:task-status").and_then(|status| status.inside.clone());
                match child.child("ac:task-body") {
                    Some(inside) => body = inside,
                    None => continue,
                }
            }
            number += 1;
            let role = if child.name == "li" { Role::Item } else { Role::Task };
            origin.start = body.start();
            origin.shell = take(&mut self.lost);
            let inside = self.blocks(&body.children, role);
            origin.shell.extend(take(&mut self.lost));
            if !inside.is_empty() {
                let first = body.children.iter().find(|node| !is_blank(node));
                paragraphs.push(matches!(first, Some(Node::Element(first)) if first.name == "p"));
            }
            items.push((marker, inside));
            origins.push(origin);
        }
        self.lost.extend(shell);
        if items.is_empty() {
            return;
        }
        if self.levels > DEEPEST_LIST {
            self.lost.add("deep list");
        }
        for ((_, item), origin) in items.iter_mut().zip(&mut origins) {
            origin.inner = item.iter_mut().map(|part| take(&mut part.origin)).collect();
        }
        // Text before the first item is a block of its own, and stays if the list goes.
        let own = if place_of(outside).is_some() { origins[0].after..origins[0].after } else { list.place.clone() };
        let place = if own.is_empty() { origins[0].places[0].start..origins[origins.len() - 1].after } else { own };
        // A blank line between two blocks of an item makes paragraphs of all items.
        let has_blank_line = |(_, parts): &(String, Vec<Part>)| {
            let without: usize = parts.iter().map(|part| part.text.len() + 1).sum();
            join(parts, true).len() > without.saturating_sub(1)
        };
        let has_paragraphs = !paragraphs.is_empty() && paragraphs.iter().all(|is_paragraph| *is_paragraph);
        let is_tight = !has_paragraphs && !items.iter().any(has_blank_line);
        let starts_with_text =
            matches!(items[0].1.first(), Some(Part { shape: Shape::Paragraph | Shape::Heading, .. }));
        let shape = Shape::List {
            sign,
            next: is_ordered.then_some(number),
            is_tight,
            interrupts: starts_with_text && first == 1,
        };
        let items: Vec<String> = items.into_iter().map(|(marker, parts)| item(&marker, parts, is_tight)).collect();
        let text = items.join(if is_tight { "\n" } else { "\n\n" });
        match parts.last_mut() {
            Some(last) if before.is_some() => {
                last.text += if is_tight && before == Some(true) { "\n" } else { "\n\n" };
                last.text += &text;
                if let Shape::List { next, .. } = &mut last.shape {
                    *next = Some(number);
                }
                last.origin.after = place.end;
                last.origin.places.push(place);
                last.origin.inner.extend(origins);
                last.origin.shell.extend(take(&mut self.lost));
            }
            _ => {
                let start = Some(origins[0].places[0].start);
                let origin = Origin { inner: origins, start, shell: take(&mut self.lost), ..Origin::of(&place) };
                parts.push(Part { origin, ..Part::new(shape, text) });
            }
        }
    }

    fn table(&mut self, parts: &mut Vec<Part>, table: &Element) {
        // Confluence stores text and captions between the rows too. They go before the table.
        let (mut trs, mut outside) = (Vec::new(), Vec::new());
        let shell = take(&mut self.lost);
        let first = parts.len();
        sort_out(table, &mut trs, &mut outside);
        for node in outside {
            self.add(parts, std::slice::from_ref(node));
        }
        self.lost.extend(shell);
        let shell = take(&mut self.lost);
        let mut origins: Vec<Origin> = Vec::new();
        // All rows get as wide as the widest one.
        let (count, widest) = (trs.len(), self.free_cells / trs.len().max(1));
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut has_header = false;
        // For each column, how many more rows a cell from above covers.
        let mut covered: Vec<usize> = Vec::new();
        // For each column, the alignment of its cells, and whether they show it.
        let mut alignments: Vec<Vec<(Option<Align>, bool)>> = Vec::new();
        for row in &trs {
            self.note(row);
            let mut origin = Origin { shell: take(&mut self.lost), ..Origin::of(&row.place) };
            let is_header =
                rows.is_empty() && row.elements().next().is_some() && row.elements().all(|c| c.name == "th");
            has_header |= is_header;
            let mut cells: Vec<String> = Vec::new();
            for cell in row.elements() {
                self.note(cell);
                while covered.get(cells.len()).is_some_and(|rows| *rows > 0) {
                    covered[cells.len()] -= 1;
                    cells.push(String::new());
                }
                origin.inner.resize_with(cells.len(), Origin::default);
                let span = |name| cell.attribute(name).and_then(|n| n.parse().ok()).unwrap_or(1).clamp(1, 1000);
                let (wide, high): (usize, usize) = (span("colspan"), span("rowspan"));
                if wide > 1 || high > 1 {
                    origin.shell.add("merged cell");
                }
                if cells.len() + wide > widest {
                    self.has_too_many_cells = true;
                    return;
                }
                let (mut text, align, inner) = self.cell(cell, cell.name == "th" && !is_header);
                origin.inner.push(inner);
                alignments.resize_with(alignments.len().max(cells.len() + wide), Vec::new);
                alignments[cells.len()].push((align, !text.is_empty()));
                for _ in 0..wide {
                    covered.resize(covered.len().max(cells.len() + 1), 0);
                    covered[cells.len()] = high - 1;
                    cells.push(take(&mut text));
                }
            }
            for rows in covered.iter_mut().skip(cells.len()) {
                *rows = rows.saturating_sub(1);
            }
            rows.push(cells);
            origin.is_bound = covered.iter().any(|rows| *rows > 0);
            origins.push(origin);
        }
        self.lost.extend(shell);
        let width = covered.len();
        if width == 0 {
            return origins.iter().for_each(|row| self.lost.extend(row.all_lost()));
        }
        self.free_cells -= count * width;
        if !has_header {
            rows.insert(0, Vec::new());
        }
        let columns: Vec<_> = alignments.iter().map(|cells| self.column(cells)).collect();
        // What is not in a row has no cell there.
        origins.iter_mut().for_each(|row| row.inner.resize_with(width, Origin::default));
        origins.iter_mut().last().into_iter().for_each(|row| row.is_bound = false);
        let start = origins.first().map(|row| row.places[0].start);
        let origin = Origin { inner: origins, start, shell: take(&mut self.lost), ..Origin::of(&table.place) };
        parts.push(Part { origin, ..Part::new(Shape::Table, self::table(rows, &columns)) });
        if parts.len() > first + 1 {
            self.bind(&mut parts[first..], table, Lost::default());
        }
    }

    /// The alignment that most cells of a column have.
    fn column(&mut self, cells: &[(Option<Align>, bool)]) -> Option<Align> {
        let shown = cells.iter().filter(|(_, is_shown)| *is_shown);
        let cells: Vec<_> = if shown.clone().next().is_some() { shown.collect() } else { cells.iter().collect() };
        let count = |align| cells.iter().filter(|(known, _)| *known == align).count();
        let most = [Some(Align::Right), Some(Align::Center), Some(Align::Left), None];
        let most = most.into_iter().max_by_key(|align| count(*align)).flatten();
        for (align, is_shown) in cells {
            if *is_shown && align.unwrap_or(Align::Left) != most.unwrap_or(Align::Left) {
                self.lost.add("alignment");
            }
        }
        most
    }

    /// A cell is one line in Markdown.
    fn cell(&mut self, cell: &Element, is_bold: bool) -> (String, Option<Align>, Origin) {
        let mut origin = Origin { shell: take(&mut self.lost), ..Origin::of(&cell.place) };
        let of_paragraphs = || {
            let mut nodes = cell.children.iter().filter(|node| !is_blank(node)).map(|node| match node {
                Node::Element(element) if element.name == "p" => alignment(element),
                _ => None,
            });
            nodes.next().filter(|first| nodes.all(|align| align == *first)).flatten()
        };
        let align = alignment(cell).or_else(of_paragraphs);
        let around = self.around.len();
        self.around.extend(is_bold.then_some(Style::Strong));
        self.around.extend(self.styles(cell));
        let mut line = self.new_line();
        (self.place, self.alignment) = (IN_CELL, align);
        self.flat(&mut line, &cell.children);
        origin.lost = take(&mut self.lost);
        // The elements that have all of the text can stay without it.
        let mut inside = cell;
        while let Some(only) = inside.only_child().filter(|only| matches!(only.name.as_str(), "p" | "div")) {
            self.note(only);
            inside = only;
        }
        origin.line = inside.inside.clone();
        origin.spans = take(&mut line.spans);
        let shell = take(&mut self.lost);
        origin.lost.remove(&shell);
        origin.shell.extend(shell);
        (self.place, self.alignment) = ("", None);
        self.around.truncate(around);
        (self.written(&finish(line), Role::Cell), align, origin)
    }

    /// Writes blocks where Markdown has only a line. Without a place of its own, a block here is text.
    fn flat(&mut self, line: &mut Line, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Element(element) if is_block(node) => {
                    line.apart();
                    self.flat_block(line, element, 0);
                    line.apart();
                }
                _ => self.inline(line, node),
            }
        }
    }

    /// `depth` is the number of lists around the block.
    fn flat_block(&mut self, line: &mut Line, element: &Element, depth: usize) {
        let place = if self.place.is_empty() { "a line" } else { self.place };
        let mut lost = |what: &str| self.lost.add(&format!("{what} in {place}"));
        let children = &element.children;
        if let Some(name) = element.macro_name() {
            let kind = Kind::of_macro(name);
            if is_code(name) || kind.is_some() {
                lost(if is_code(name) { "code" } else { name });
                if let Some(kind) = kind {
                    line.exactly(&format!("[!{}]", kind.name()));
                    line.text(" ");
                }
                self.flat(line, element.title().map_or(&[], |title| &title.children));
            } else {
                self.macro_inline(line, element, name);
            }
            line.apart();
            if let Some(body) = element.child("ac:plain-text-body") {
                code_lines(line, &body.text());
            }
            return self.flat(line, element.child("ac:rich-text-body").map_or(&[], |body| &body.children));
        }
        match element.name.as_str() {
            "ul" | "ol" | "ac:task-list" => {
                lost("list");
                self.flat_list(line, element, depth);
            }
            "pre" => {
                lost("code");
                let mut code = String::new();
                self.code_text(&mut code, children);
                code_lines(line, &code);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                lost("heading");
                line.start(Style::Strong);
                self.flat(line, children);
                line.end();
            }
            "blockquote" => {
                lost("quote");
                self.flat(line, children);
            }
            "hr" => {
                lost("line");
                line.text("---");
            }
            "table" => {
                lost("table");
                let (mut rows, mut outside) = (Vec::new(), Vec::new());
                sort_out(element, &mut rows, &mut outside);
                for node in outside {
                    self.flat(line, std::slice::from_ref(node));
                }
                for row in rows {
                    line.apart();
                    for (i, cell) in row.elements().enumerate() {
                        self.note(cell);
                        line.text(if i == 0 { "" } else { " | " });
                        self.flat(line, &cell.children);
                    }
                }
            }
            _ => self.formatted(line, element),
        }
        self.note(element);
    }

    fn flat_list(&mut self, line: &mut Line, list: &Element, depth: usize) {
        let mut number = first_number(list);
        for node in &list.children {
            line.apart();
            let child = match node {
                Node::Element(child) if matches!(child.name.as_str(), "li" | "ac:task") => child,
                Node::Element(child) if is_block(node) => {
                    self.flat_block(line, child, depth + 1);
                    continue;
                }
                _ => {
                    self.inline(line, node);
                    continue;
                }
            };
            self.note(child);
            let marker = match list.name.as_str() {
                "ol" => format!("{number}."),
                _ if child.name == "li" => "-".to_owned(),
                _ => format!("- {}", checkbox(child)),
            };
            number += 1;
            line.exactly(&format!("{}{marker}", "  ".repeat(depth)));
            line.text(" ");
            let mut is_start = true;
            let body = child.child("ac:task-body").filter(|_| child.name == "ac:task").unwrap_or(child);
            for node in &body.children {
                match node {
                    Node::Element(block) if is_block(node) => {
                        if !take(&mut is_start) {
                            line.apart();
                        }
                        self.flat_block(line, block, depth + 1);
                        line.apart();
                    }
                    _ => {
                        is_start &= is_blank(node);
                        self.inline(line, node);
                    }
                }
            }
        }
    }

    fn inline(&mut self, line: &mut Line, node: &Node) {
        let first = line.letters;
        self.inline_node(line, node);
        let is_text = matches!(node, Node::Text(_));
        line.spans.push(Span { is_text, letters: first..line.letters, place: node.place().clone() });
    }

    fn inline_node(&mut self, line: &mut Line, node: &Node) {
        let element = match node {
            Node::Text(text) if self.in_code => return line.code(text),
            Node::Text(text) => {
                // `Line` takes all white space for that of HTML. U+3000 is a letter wide, and some paragraphs start with it.
                for (i, text) in text.split('\u{3000}').enumerate() {
                    if i > 0 {
                        line.exactly("\u{3000}");
                    }
                    line.text(text);
                }
                return;
            }
            Node::Element(element) => element,
        };
        if let Some(name) = element.macro_name() {
            return self.macro_inline(line, element, name);
        }
        if is_resource(node) {
            let (name, target) = self.named(element);
            self.start_link(line, &target);
            line.text(&name);
            return line.end();
        }
        self.note(element);
        let attribute = |name| element.attribute(name).unwrap_or_default();
        match element.name.as_str() {
            "br" => line.line_break(),
            "a" => {
                let target = self.link_target(attribute("href"));
                self.start_link(line, &target);
                self.flat(line, &element.children);
                line.end();
            }
            "ac:link" => self.page_link(line, element),
            "img" => {
                let target = self.link_target(attribute("src"));
                self.image(line, [attribute("alt"), attribute("title"), attribute("width")], target);
            }
            "ac:image" => {
                let [alt, title, width] = ["ac:alt", "ac:title", "ac:width"].map(attribute);
                match self.image_file(element) {
                    Some(path) => line.image(alt, title, width, path),
                    None => {
                        let target = self.resource(element).1;
                        self.image(line, [alt, title, width], target);
                    }
                }
                if let Some(caption) = element.child("ac:caption") {
                    self.lost.add("image caption");
                    line.apart();
                    self.flat(line, &caption.children);
                    line.apart();
                }
            }
            "ac:emoticon" => match emoji(attribute("ac:emoji-id")) {
                Some(emoji) => line.text(&emoji),
                None => line.text(&format!(":{}:", attribute("ac:name"))),
            },
            "time" if !attribute("datetime").is_empty() => line.text(attribute("datetime")),
            "ac:placeholder" | "style" | "script" => {}
            _ => self.formatted(line, element),
        }
    }

    /// A viewer opens an image without a click, so one that is not of the web is text. `data:` has the image in it.
    fn image(&mut self, line: &mut Line, [alt, title, width]: [&str; 3], target: String) {
        const SCHEMES: &[&str] = &["http", "https", "attachment", "data"];
        let is_shown = |(scheme, _): (&str, &str)| SCHEMES.iter().any(|s| scheme.trim().eq_ignore_ascii_case(s));
        if target.split_once(':').is_none_or(is_shown) {
            return line.image(alt, title, width, target);
        }
        self.lost.add("image address");
        line.text(&format!("[image {}", target.trim()));
        let options = [("alt", alt), ("title", title)].into_iter().filter(|(_, value)| !value.trim().is_empty());
        for (i, (name, value)) in options.enumerate() {
            line.text(if i == 0 { ": " } else { ", " });
            line.text(&format!("{name}={value}"));
        }
        line.text("]");
    }

    /// Writes what is in an element with the format that the element gives it.
    fn formatted(&mut self, line: &mut Line, element: &Element) {
        let (styles, in_code) = (self.styles(element), self.in_code);
        styles.iter().for_each(|style| line.start(*style));
        self.in_code |= has_code(&element.name);
        self.flat(line, &element.children);
        self.in_code = in_code;
        styles.iter().for_each(|_| line.end());
    }

    /// The text of code that is no macro. Confluence stores elements in it.
    fn code_text(&mut self, code: &mut String, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Text(text) => code.push_str(text),
                Node::Element(element) if element.name == "br" => code.push('\n'),
                Node::Element(element) if is_drawn(node) => {
                    let is_text = |child: &&Element| {
                        matches!(child.name.as_str(), "ac:link-body" | "ac:plain-text-link-body")
                            && !child.text().is_empty()
                    };
                    // `Line` does not keep the white space.
                    if let Some(text) = element.elements().find(is_text).filter(|_| element.name == "ac:link") {
                        let (_, target) = self.resource(element);
                        if !target.is_empty() || element.attribute("ac:anchor").is_some() {
                            self.lost.add("link in code");
                        }
                        self.code_text(code, &text.children);
                        continue;
                    }
                    let mut line = Line::default();
                    let before = self.noted.len();
                    self.inline(&mut line, node);
                    for (shown, _) in self.noted.drain(before..) {
                        self.lost.add(&format!("macro {}", shown.name));
                    }
                    if element.name == "ac:link" && line.has_target() {
                        self.lost.add("link in code");
                    }
                    code.push_str(&line.shown());
                }
                Node::Element(element) => {
                    let is_line = is_block(node) || matches!(element.name.as_str(), "li" | "tr");
                    let end_line = |code: &mut String| {
                        if is_line && !code.is_empty() && !code.ends_with('\n') {
                            code.push('\n');
                        }
                    };
                    end_line(code);
                    self.note(element);
                    if element.attribute("href").is_some_and(|target| target != element.text()) {
                        self.lost.add("link in code");
                    }
                    if matches!(element.name.as_str(), "img" | "ac:image") {
                        self.lost.add("image in code");
                    }
                    self.code_text(code, &element.children);
                    end_line(code);
                }
            }
        }
    }

    /// A relative URL starts at the page. In Markdown it would be the path of a file, whose image a write attaches.
    ///
    /// Any other target stays, also `file:///a.svg` and `C:\a.svg`: a reader opens it with a click only.
    fn link_target(&mut self, url: &str) -> String {
        if let Some(anchor) = url.strip_prefix('#') {
            return self.here(anchor);
        }
        match Url::parse(url) {
            Err(url::ParseError::RelativeUrlWithoutBase) if !url.is_empty() => {
                below(self.base, &["pages", "viewpage.action"]).join(url).map_or(url.to_owned(), String::from)
            }
            _ => url.to_owned(),
        }
    }

    /// The target of a link to an anchor or a heading of this page.
    fn here(&mut self, anchor: &str) -> String {
        let key: String = anchor.split_whitespace().collect();
        let name = self.names.get(&key).map_or(anchor, String::as_str);
        self.targets.insert(name.to_owned());
        format!("#{name}")
    }

    /// Ends with `line.end()`.
    fn start_link(&mut self, line: &mut Line, target: &str) {
        if line.in_link() {
            self.lost.add("link in a link");
        }
        line.start_link(if line.in_link() { "" } else { target });
    }

    fn page_link(&mut self, line: &mut Line, element: &Element) {
        let anchor = element.attribute("ac:anchor");
        match element.anchor_here().and_then(|anchor| self.note_number(anchor)) {
            Some(("fn-", number)) => return line.piece(Piece::Note(number)),
            Some(_) => return,
            None => {}
        }
        if let Some(name) = self.mention(element).filter(|_| !self.in_code && !line.in_link()) {
            self.mentioned.insert(name.clone());
            return line.piece(Piece::Mention(name));
        }
        let (mut name, mut target) = self.resource(element);
        match (anchor, target.is_empty()) {
            (Some(anchor), true) => {
                target = self.here(anchor);
                name = anchor.to_owned();
            }
            // The server puts the title of the page into the anchor.
            (Some(anchor), false) if !anchor.is_empty() => {
                self.lost.add("place in another page");
                target += &format!("#{anchor}");
            }
            _ => {}
        }
        self.start_link(line, &target);
        let before = line.added;
        for node in &element.children {
            match node {
                Node::Element(child) if matches!(child.name.as_str(), "ac:link-body" | "ac:plain-text-link-body") => {
                    self.flat(line, &child.children);
                }
                Node::Element(child) if child.name.starts_with("ri:") => {}
                _ if is_blank(node) => {}
                _ => self.flat(line, std::slice::from_ref(node)),
            }
        }
        if line.added == before {
            line.text(&name);
        }
        line.end();
    }

    /// The name in the mention that a link to a user is. A link with a text of its own shows no name, so it is none.
    fn mention(&self, link: &Element) -> Option<String> {
        let user =
            link.child("ri:user").filter(|_| link.children.iter().all(|node| is_resource(node) || is_empty(node)))?;
        let named = |name: &String| is_user(name) && !name.starts_with(USER_KEY);
        match (user.attribute("ri:username"), user.attribute("ri:userkey")) {
            (Some(name), _) => Some(name.to_owned()).filter(named),
            (None, Some(key)) => {
                (self.users)(key).filter(named).or(Some(format!("{USER_KEY}{key}")).filter(|name| is_user(name)))
            }
            _ => None,
        }
    }

    /// The number of the footnote that an anchor of `markdown_to_storage` belongs to, with the start of the anchor: `fn-` is
    /// at the note and `fnref-` where the text refers to it.
    fn note_number(&self, anchor: &str) -> Option<(&'static str, usize)> {
        ["fn-", "fnref-"].into_iter().find_map(|start| {
            let number = anchor.strip_prefix(start)?.parse().ok()?;
            (1..=self.notes).contains(&number).then_some((start, number))
        })
    }

    /// The name and the target of what a link or an image points at. A user has no target.
    fn resource(&mut self, holder: &Element) -> (String, String) {
        let resource = holder.elements().find(|child| child.name.starts_with("ri:"));
        resource.map(|resource| self.named(resource)).unwrap_or_default()
    }

    fn named(&mut self, resource: &Element) -> (String, String) {
        let attribute = |name| resource.attribute(name).unwrap_or_default().to_owned();
        let space = resource.attribute("ri:space-key").unwrap_or(self.space);
        let titled = |path: &[&str], title: &str| {
            format!("{}/{}", below(self.base, path), byte_serialize(title.as_bytes()).collect::<String>())
        };
        match resource.name.as_str() {
            "ri:page" => {
                let title = attribute("ri:content-title");
                let target = titled(&["display", space], &title);
                (title, target)
            }
            "ri:blog-post" => {
                let (title, day) = (attribute("ri:content-title"), attribute("ri:posting-day"));
                let mut path = vec!["display", space];
                path.extend(day.split('/'));
                let target = titled(&path, &title);
                (title, target)
            }
            "ri:attachment" => {
                let name = attribute("ri:filename");
                let (_, page) = self.resource(resource);
                let page = if page.is_empty() { page } else { page + "#" };
                (name.clone(), format!("{page}attachment:{name}"))
            }
            "ri:url" => (attribute("ri:value"), self.link_target(&attribute("ri:value"))),
            "ri:space" => (space.to_owned(), below(self.base, &["display", space]).into()),
            "ri:content-entity" => {
                let id = attribute("ri:content-id");
                (id.clone(), format!("{}?pageId={id}", below(self.base, &["pages", "viewpage.action"])))
            }
            "ri:user" => {
                self.lost.add("user link");
                let user = resource.attribute("ri:username").or(resource.attribute("ri:userkey")).unwrap_or_default();
                (format!("@{user}"), String::new())
            }
            name => {
                let values: Vec<&str> = resource.attributes.iter().map(|(_, value)| value.as_str()).collect();
                let shown = format!("{name} {}", values.join(" "));
                self.lost.add(name);
                (shown, String::new())
            }
        }
    }

    /// The URL of the file with an image that is attached to this page.
    fn image_file(&mut self, element: &Element) -> Option<String> {
        let attachment = element.child("ri:attachment").filter(|attachment| attachment.elements().next().is_none())?;
        let name = attachment.attribute("ri:filename")?;
        let path = relative_url(&(self.file)(name)?.path);
        self.files.insert(path.clone(), name.to_owned());
        Some(path)
    }

    fn macro_block(&mut self, parts: &mut Vec<Part>, element: &Element, name: &str) {
        let code = element.child("ac:plain-text-body").map(Element::text);
        let rich = element.child("ac:rich-text-body");
        let body = rich.map_or(&[][..], |body| &body.children);
        let line = element.child("ac:plain-text-body").and_then(|body| body.inside.clone());
        let (first, whole) = (parts.len(), Origin::of(&element.place));
        if let Some(code) = &code
            && let Some((language, _)) = self.macros.iter().find(|(_, known)| *known == name)
        {
            for parameter in element.parameters() {
                let option = parameter.attribute("ac:name").unwrap_or_default();
                // Confluence adds this one by itself when somebody edits the page.
                if option != "atlassian-macro-output-type" {
                    self.lost.add(format!("macro {name} option {option}").trim_end());
                }
            }
            let origin = Origin { line, shell: take(&mut self.lost), ..whole };
            parts.push(Part { origin, ..code_block(language, code) });
            self.add(parts, body);
            if parts.len() > first + 1 {
                self.bind(&mut parts[first..], element, Lost::default());
            }
            return;
        }
        if let Some(kind) = Kind::of_macro(name) {
            self.note(element);
            let shell = take(&mut self.lost);
            let (title, spans) = self.title(element, None).unwrap_or_default();
            let title = if title.is_empty() { title } else { format!(" {title}") };
            let lost = take(&mut self.lost);
            let mut inside = Vec::from_iter(code.map(|code| code_block("", &code)));
            for (part, body) in inside.iter_mut().zip(element.child("ac:plain-text-body")) {
                part.origin = Origin { line: line.clone(), ..Origin::of(&body.place) };
            }
            self.add_to(&mut inside, body, Role::Paragraph);
            let text = quote(&format!("[!{}]{title}\n{}", kind.name(), join(&inside, false)));
            let inner = inside.iter_mut().map(|part| take(&mut part.origin)).collect();
            let start = rich.and_then(Element::start);
            let line = element.title().and_then(|title| title.inside.clone());
            let origin = Origin { inner, start, line, spans, lost, shell, ..whole };
            return parts.push(Part { origin, ..Part::new(Shape::Quote, text) });
        }
        if is_code(name) {
            if let Some((title, spans)) = self.title(element, Some(Style::Strong)) {
                self.lost.add("code title");
                let origin = Origin { spans, shell: take(&mut self.lost), ..Origin::default() };
                parts.push(Part { origin, ..Part::new(Shape::Paragraph, title) });
            }
            // The server writes `{code:java}` without a name for the language.
            let unnamed = || element.parameter("").filter(|_| name == "code");
            let language = element.parameter("language").or_else(unnamed).map(Element::text).unwrap_or_default();
            let language = language.trim();
            // Written again the block is the macro of its language.
            if self.macros.contains_key(language) {
                self.lost.add(&format!("macro {name} language {language}"));
            }
            let origin = Origin { line, shell: take(&mut self.lost), ..whole };
            parts.push(Part { origin, ..code_block(language, &code.unwrap_or_default()) });
        } else {
            let mut shown = self.new_line();
            self.macro_inline(&mut shown, element, name);
            shown.spans.push(Span { is_text: false, letters: 0..shown.letters, place: element.place.clone() });
            self.end_paragraph(parts, shown, None);
            let (is_whole, end) = (code.is_none(), element.place.end);
            for part in &mut parts[first..] {
                let inside = rich.and_then(|rich| rich.inside.clone()).filter(|_| is_whole);
                let (places, after) = match inside {
                    Some(inside) => (vec![element.place.start..inside.start, inside.end..end], inside.start),
                    None => (whole.places.clone(), end),
                };
                let (spans, shell) = (take(&mut part.origin.spans), take(&mut part.origin.lost));
                part.origin = Origin { places, after, spans, shell, ..Origin::default() };
            }
            parts.extend(code.map(|code| Part { origin: Origin { line, ..whole }, ..code_block("", &code) }));
            if is_whole {
                return self.add(parts, body);
            }
        }
        self.add(parts, body);
        if parts.len() > first + 1 {
            self.bind(&mut parts[first..], element, Lost::default());
        }
    }

    fn title(&mut self, element: &Element, style: Option<Style>) -> Option<(String, Vec<Span>)> {
        let mut line = Line::default();
        style.into_iter().for_each(|style| line.start(style));
        self.flat(&mut line, &element.title()?.children);
        let spans = take(&mut line.spans);
        let pieces = finish(line);
        let role = if style.is_some() { Role::Paragraph } else { Role::Title };
        (!pieces.is_empty()).then(|| (self.written(&pieces, role), spans))
    }

    fn macro_inline(&mut self, line: &mut Line, element: &Element, name: &str) {
        match name {
            "anchor" => {
                let anchor = element.parameter("").map(Element::text).unwrap_or_default().trim().to_owned();
                if self.note_number(&anchor).is_none() {
                    line.text(&format!("{{#{anchor}}}"));
                    *self.anchors.entry(anchor).or_default() += 1;
                }
            }
            _ => {
                let has_body = element.elements().any(|child| child.name.ends_with("-text-body"));
                // In a cell a bar has a backslash that is not of the value, and with another one before it, it ends the cell.
                let is_whole = |shown: &Macro| self.place != IN_CELL || !shown.to_string().contains("\\|");
                let shown = element.notation(name).filter(is_whole).filter(|_| !self.in_code && !line.in_link());
                if has_body || shown.is_none() {
                    self.lost.add(&format!("macro {name}"));
                }
                if let Some(shown) = shown {
                    self.noted.push((shown.clone(), has_body));
                    return line.piece(Piece::Macro(shown));
                }
                line.text(&format!("[macro {name}"));
                for (i, (key, parameter)) in element.shown_parameters().enumerate() {
                    line.text(if i == 0 { ": " } else { ", " });
                    if !key.is_empty() {
                        line.text(&format!("{key}="));
                    }
                    for (i, node) in parameter.children.iter().enumerate() {
                        // Nothing is between the resources of a list.
                        line.text(if i > 0 && is_resource(node) { " " } else { "" });
                        self.flat(line, std::slice::from_ref(node));
                    }
                }
                line.text("]");
            }
        }
    }

    fn styles(&self, element: &Element) -> Vec<Style> {
        let decoration = property(element, "text-decoration").unwrap_or_default();
        let lines = [("line-through", Style::Deleted), ("underline", Style::Underlined)];
        let lines = lines.into_iter().filter(|(line, _)| decoration.split_whitespace().any(|word| word == *line));
        let marked = self.is_marked(element).then_some(Style::Marked);
        style(&element.name).into_iter().chain(lines.map(|(_, style)| style)).chain(marked).collect()
    }

    fn is_marked(&self, element: &Element) -> bool {
        element.name == "span" && self.theme.confluence.mark.is_on(|name| property(element, name))
    }

    /// Counts what is lost by showing only the content of `element`.
    fn note(&mut self, element: &Element) {
        let theme = &self.theme.confluence;
        let own = match element.name.as_str() {
            name if has_code(name) => Some(&theme.code),
            _ if self.is_marked(element) => Some(&theme.mark),
            _ => None,
        };
        let has = |name| property(element, name).is_some_and(|value| !own.is_some_and(|own| own.has(name, value)));
        let attribute = |name| element.attribute(name).is_some();
        let has_colour =
            |parameter: &Element| parameter.attribute("ac:name").is_some_and(|name| name.ends_with("Color"));
        // Confluence 9 writes the colour of normal text as `--ds-text` and shows it without the value after the comma. Its
        // editor makes that of the plain values too.
        let is_normal = property(element, "color").map(stored).is_some_and(|colour| {
            colour.starts_with("var(--ds-text,")
                || ["var(--ds-text)", "black", "rgb(0,0,0)", "rgb(51,51,51)", "rgb(23,43,77)"].contains(&&*colour)
        });
        if has("color") && !is_normal
            || ["background-color", "background"].into_iter().any(has)
            || ["color", "bgcolor", "data-highlight-colour"].into_iter().any(attribute)
            || element.macro_name().is_some() && element.elements().any(has_colour)
        {
            self.lost.add("colour");
        }
        if has("font-size") || element.name == "big" || element.name == "font" && attribute("size") {
            self.lost.add("text size");
        }
        if property(element, "display").is_some_and(|value| value.trim_start().to_ascii_lowercase().starts_with("none"))
        {
            self.lost.add("hidden text");
        }
        let is_indented =
            property(element, "margin-left").is_some_and(|left| left.contains(|c| matches!(c, '1'..='9')));
        if is_indented || text_align(element) == Some("justify") {
            self.lost.add("alignment");
        }
        match element.name.as_str() {
            "p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let align = alignment(element).filter(|align| *align != Align::Left);
                if align.is_some() && align != self.alignment {
                    self.lost.add("alignment");
                }
            }
            "img" | "ac:image" => {
                let value = |name| element.attribute(name).or(element.attribute(&format!("ac:{name}")));
                if value("width").or(value("height")).is_some() && value("width").and_then(pixels).is_none() {
                    self.lost.add("image size");
                }
                if value("align").is_some() {
                    self.lost.add("image layout");
                }
                if element.child("ri:attachment").is_some_and(|image| image.elements().next().is_some()) {
                    self.lost.add("image of another page");
                }
            }
            "ac:layout-section" => {
                if element.elements().filter(|child| child.name == "ac:layout-cell").count() > 1 {
                    self.lost.add("layout");
                }
            }
            "ac:inline-comment-marker" => self.lost.add("inline comment"),
            "ac:placeholder" => self.lost.add("placeholder"),
            "ac:emoticon" => self.lost.add("emoticon"),
            "time" => self.lost.add("date"),
            name @ ("style" | "script") => self.lost.add(name),
            "ac:structured-macro"
            | "ac:macro"
            | "ac:link"
            | "ac:task-list"
            | "ac:task"
            | "ac:layout"
            | "ac:layout-cell" => {}
            name if name.contains(':') => self.lost.add(name),
            "a" | "abbr" | "bdi" | "big" | "blockquote" | "br" | "caption" | "code" | "dd" | "dl" | "dt" | "font"
            | "hr" | "kbd" | "label" | "li" | "ol" | "pre" | "samp" | "span" | "table" | "td" | "th" | "tr" | "tt"
            | "ul" | "wbr" => {}
            name if style(name).is_some() || element.children.iter().any(is_block) => {}
            name => self.lost.add(&format!("<{name}>")),
        }
    }
}

/// The number of an item in Markdown has no more than nine digits.
fn first_number(list: &Element) -> u64 {
    let after = list.elements().count().saturating_sub(1) as u64;
    let start = list.attribute("start").and_then(|start| start.parse::<u64>().ok());
    start.filter(|start| start.saturating_add(after) < 1_000_000_000).unwrap_or(1)
}

/// The id has the code points of the emoji, as `1f468-200d-1f4bb`. One that is only of Atlassian has a name for an id.
fn emoji(id: &str) -> Option<String> {
    let character = |code| u32::from_str_radix(code, 16).ok().and_then(char::from_u32).filter(|c| !c.is_control());
    id.split('-').map(character).collect()
}

fn checkbox(task: &Element) -> &'static str {
    let is_done = task.child("ac:task-status").is_some_and(|status| status.text().trim() == "complete");
    if is_done { "[x]" } else { "[ ]" }
}

fn code_block(language: &str, code: &str) -> Part {
    Part::new(Shape::Code, fence(language, &format!("{}\n", trimmed(code))))
}

/// Each line of code is code of its own.
fn code_lines(line: &mut Line, code: &str) {
    for code in trimmed(code).split('\n') {
        line.code(code);
        line.line_break();
    }
}

/// The pieces of a line without U+3000 at its end, which `item` and `note` would cut off after the escapes are made.
fn finish(line: Line) -> Vec<Piece> {
    let mut pieces = line.finish();
    while let Some(Piece::Text(_) | Piece::Break) = pieces.last() {
        if let Some(Piece::Text(text)) = pieces.last_mut() {
            text.truncate(text.trim_end().len());
            if !text.is_empty() {
                break;
            }
        }
        pieces.pop();
    }
    pieces
}

/// What a line says without its marks, as `plain` of the model.
fn plain(pieces: &[Piece]) -> String {
    let text = pieces.iter().map(|piece| match piece {
        Piece::Text(text) | Piece::Code(text) | Piece::Url(text) | Piece::Image { alt: text, .. } => text.clone(),
        Piece::Break => " ".to_owned(),
        Piece::Mention(name) => format!("[~{name}]"),
        Piece::Macro(shown) => shown.to_string(),
        _ => String::new(),
    });
    text.collect()
}

/// How links in Markdown name the headings, by the anchors that Confluence gives them: the text without white space, and
/// from the second of the same text on with a number. `targets` are the names in the links to this page.
fn names(headings: &[String], anchors: &HashMap<String, usize>, targets: &HashSet<String>) -> HashMap<String, String> {
    // Confluence has no text for an anchor. In Markdown one that no link goes to is text.
    let shown: Vec<String> = headings.iter().map(|text| without_anchors(text, |name| targets.contains(name))).collect();
    let mut names = HashMap::new();
    let mut earlier = HashMap::new();
    for (text, name) in headings.iter().zip(heading_names(&shown)) {
        let text = without_anchors(&in_anchor(text), |name| anchors.contains_key(name));
        let anchor: String = text.split_whitespace().collect();
        let count: &mut usize = earlier.entry(anchor.clone()).or_default();
        let anchor = if *count == 0 { anchor } else { format!("{anchor}.{count}") };
        *count += 1;
        if !anchor.is_empty() && !anchors.contains_key(&anchor) {
            names.entry(anchor).or_insert(name);
        }
    }
    names
}

/// `text` without each `{#name}` that is an anchor.
pub fn without_anchors(text: &str, is_anchor: impl Fn(&str) -> bool) -> String {
    let mut parts = text.split("{#");
    let mut rest = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        match part.split_once('}').filter(|(name, _)| is_anchor(name)) {
            Some((_, after)) => rest += after,
            None => rest.extend(["{#", part]),
        }
    }
    rest.trim().to_owned()
}

/// The footnotes that `markdown_to_storage` put at the end of a body, and what is before them.
fn notes(nodes: &[Node]) -> Option<(&[Node], Vec<&Element>)> {
    let end = nodes.iter().rposition(|node| !is_blank(node))?;
    let start = nodes[..end].iter().rposition(|node| !is_blank(node))?;
    let (Node::Element(rule), Node::Element(list)) = (&nodes[start], &nodes[end]) else { return None };
    let has_text = list.children.iter().any(|node| matches!(node, Node::Text(text) if !text.trim().is_empty()));
    if rule.name != "hr" || list.name != "ol" || has_text {
        return None;
    }
    let notes: Vec<&Element> = list.elements().collect();
    let has_anchor = |(note, number): (&&Element, usize)| {
        let first = note.elements().next().filter(|first| first.name == "p");
        let anchor =
            first.and_then(|first| first.elements().next()).filter(|anchor| anchor.macro_name() == Some("anchor"));
        let name = anchor.and_then(|anchor| anchor.parameter("")).map(Element::text);
        name.is_some_and(|name| name == format!("fn-{number}"))
    };
    if notes.is_empty() || !notes.iter().zip(1..).all(has_anchor) {
        return None;
    }
    let mut links = HashMap::new();
    collect_links(nodes, &mut links);
    let only =
        |anchor: String, text: &str| links.get(anchor.as_str()).is_some_and(|t| t.len() == 1 && t.contains(text));
    let is_whole = |n: usize| only(format!("fn-{n}"), &format!("[{n}]")) && only(format!("fnref-{n}"), "↩");
    (1..=notes.len()).all(is_whole).then_some((&nodes[..start], notes))
}

/// The anchors of links into the same page, with what the links say.
fn collect_links<'n>(nodes: &'n [Node], links: &mut HashMap<&'n str, HashSet<String>>) {
    for node in nodes {
        if let Node::Element(element) = node {
            if let Some(anchor) = element.anchor_here() {
                links.entry(anchor).or_default().insert(element.text());
            }
            collect_links(&element.children, links);
        }
    }
}

/// The names of the attachments of this page that the nodes refer to.
fn collect_attachments(nodes: &[Node], names: &mut HashSet<String>) {
    for node in nodes {
        if let Node::Element(element) = node {
            if element.name == "ri:attachment" && element.elements().next().is_none() {
                names.extend(element.attribute("ri:filename").map(str::to_owned));
            }
            collect_attachments(&element.children, names);
        }
    }
}

/// The rows of a table, and what is in it but in no cell.
fn sort_out<'n>(part: &'n Element, rows: &mut Vec<&'n Element>, outside: &mut Vec<&'n Node>) {
    for node in &part.children {
        match node {
            Node::Element(element) => match element.name.as_str() {
                "thead" | "tbody" | "tfoot" => sort_out(element, rows, outside),
                "tr" => {
                    rows.push(element);
                    outside.extend(element.children.iter().filter(|child| matches!(child, Node::Text(_))));
                }
                "colgroup" | "col" => {}
                _ => outside.push(node),
            },
            Node::Text(_) => outside.push(node),
        }
    }
}

/// A URL for the target of an image. The space stays where the parser does not cut it off, as `line` allows for it.
pub(crate) fn relative_url(path: &str) -> String {
    let inside = path.trim_matches(' ');
    let start = path.len() - path.trim_start_matches(' ').len();
    let mut url = "%20".repeat(start);
    for c in inside.chars() {
        match c {
            '%' | '#' | '?' | '&' | '<' | '>' | '\\' | '\0'..='\x1f' => url += &format!("%{:02X}", u32::from(c)),
            _ => url.push(c),
        }
    }
    url + &"%20".repeat(path.len().saturating_sub(start + inside.len()))
}

/// Code without the ends of lines around it, which do not show.
fn trimmed(code: &str) -> String {
    let code = code.replace("\r\n", "\n").replace('\r', "\n");
    code.strip_prefix('\n').unwrap_or(&code).trim_end_matches('\n').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEME;
    use crate::{CodeBlock, File, markdown_to_storage, with_source};

    fn convert(storage: &str) -> Result<Converted, String> {
        convert_with(storage, &|_| None)
    }

    fn convert_with(storage: &str, path: &dyn Fn(&str) -> Option<String>) -> Result<Converted, String> {
        let file = |name: &str| path(name).map(|path| File { path, content: b"" });
        storage_to_markdown(
            storage,
            &Url::parse("https://wiki.example.com/c").expect("URL"),
            "DEV",
            &file,
            &Macros::new(),
            &|_| None,
            &THEME,
        )
    }

    #[test]
    fn a_macro_can_be_the_code_block_that_it_shows() {
        let macros = Macros::from([("puml".to_owned(), "plantuml".to_owned())]);
        let convert = |storage: &str| {
            let base = Url::parse("https://wiki.example.com/c").expect("URL");
            let got =
                storage_to_markdown(storage, &base, "DEV", &|_| None, &macros, &|_| None, &THEME).expect("Markdown");
            (got.text, got.lost.to_string())
        };
        let body = "<ac:plain-text-body><![CDATA[a -> b\n\n  c]]></ac:plain-text-body>";
        let block = "```puml\na -> b\n\n  c\n```";
        assert_eq!(convert(&macro_of("plantuml", body)), (block.to_owned(), String::new()));
        let options =
            "<ac:parameter ac:name=\"type\">dot</ac:parameter><ac:parameter ac:name=\"width\">9</ac:parameter>";
        let lost = "macro plantuml option type, macro plantuml option width".to_owned();
        assert_eq!(convert(&macro_of("plantuml", &format!("{options}{body}"))), (block.to_owned(), lost));
        for unnamed in
            ["<ac:default-parameter>dot</ac:default-parameter>", "<ac:parameter ac:name=\"\">dot</ac:parameter>"]
        {
            let lost = "macro plantuml option".to_owned();
            assert_eq!(convert(&macro_of("plantuml", &format!("{unnamed}{body}"))), (block.to_owned(), lost));
        }
        let added = "<ac:parameter ac:name=\"atlassian-macro-output-type\">INLINE</ac:parameter>";
        assert_eq!(convert(&macro_of("plantuml", &format!("{added}{body}"))), (block.to_owned(), String::new()));
        let rich = macro_of("plantuml", "<ac:rich-text-body><p>a</p></ac:rich-text-body>");
        assert_eq!(convert(&rich), ("[macro plantuml]\n\na".to_owned(), "macro plantuml".to_owned()));
        let both = macro_of("plantuml", &format!("{body}<ac:rich-text-body><p>a</p></ac:rich-text-body>"));
        assert_eq!(convert(&both), (format!("{block}\n\na"), String::new()));
    }

    /// Written again it is the macro of the language, which shows something else.
    #[test]
    fn code_in_a_language_that_has_a_macro_is_named() {
        let macros = Macros::from([("puml".to_owned(), "plantuml".to_owned())]);
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        for (language, lost) in [("puml", "macro code language puml"), ("java", "")] {
            let parameter = format!("<ac:parameter ac:name=\"language\">{language}</ac:parameter>");
            let body = "<ac:plain-text-body><![CDATA[a]]></ac:plain-text-body>";
            let storage = macro_of("code", &format!("{parameter}{body}"));
            let got =
                storage_to_markdown(&storage, &base, "DEV", &|_| None, &macros, &|_| None, &THEME).expect("Markdown");
            assert_eq!((got.text, got.lost.to_string()), (format!("```{language}\na\n```"), lost.to_owned()));
        }
    }

    #[test]
    fn a_macro_that_the_reader_knows_can_be_the_one_of_a_language() {
        let macros = Macros::from([("log".to_owned(), "noformat".to_owned()), ("box".to_owned(), "info".to_owned())]);
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        let markdown = "```log\na\n```\n\n```box\nb\n```\n\n> [!note]\n> c";
        let body = markdown_to_storage(markdown, &|_| None, &|_| None, &macros, &THEME).expect("storage format");
        let got =
            storage_to_markdown(&body.text, &base, "DEV", &|_| None, &macros, &|_| None, &THEME).expect("Markdown");
        assert_eq!((got.text.as_str(), got.lost.to_string()), (markdown, String::new()), "{}", body.text);
    }

    #[track_caller]
    fn check(storage: &str, expected: &str) {
        let got = convert(storage).unwrap_or_else(|e| panic!("{e}: {storage}"));
        assert_eq!(got.text, expected, "from {storage}");
        assert_eq!(got.lost, Lost::default(), "from {storage}");
    }

    #[track_caller]
    fn check_lost(storage: &str, expected: &str, lost: &[(&str, usize)]) {
        let got = convert(storage).unwrap_or_else(|e| panic!("{e}: {storage}"));
        assert_eq!(got.text, expected, "from {storage}");
        let lost = lost.iter().map(|(what, count)| ((*what).to_owned(), *count)).collect();
        assert_eq!(got.lost, Lost(lost), "from {storage}");
    }

    #[test]
    fn text_and_marks() {
        check(
            "<p>One</p>\n<p>Two <strong>b</strong> <em>i</em> <code>a*b</code> <del>x</del></p>",
            "One\n\nTwo **b** *i* `a*b` ~~x~~",
        );
        check("<h1>A</h1><h3>B <br/>b</h3><p>c</p><hr/><p></p><p>d</p>", "# A\n\n### B<br>b\n\nc\n\n---\n\nd");
        check("<p>a\n  b&nbsp;&eacute;&amp;&#54620;&#x41;&lt;T&gt;</p>", "a b é&한A<T>");
        check("<p>a<strong> b </strong>c<em></em> <strong> </strong>d</p>", "a **b** c d");
        check("<p>a&nbsp;&nbsp;b</p>", "a b");
        check("<p>\u{3000}a\u{3000}b \u{3000} c</p>", "\u{3000}a\u{3000}b \u{3000} c");
        // At the end it does not show, and without it `-` can start a list.
        check("<ul><li>-\u{3000}<br/>\u{3000}</li></ul><p>\u{3000}</p>", "- \\-");
        check("<p>a<br/> b</p>", "a\nb");
        check("<p><br/>a<br/><br/>b<strong>c<br/></strong><br/></p>", "a<br><br>b**c**");
        check("<p>x<sup> 2 </sup>y<a href=\"https://x.y/\"> z </a>w</p>", "x <sup>2</sup> y [z](https://x.y/) w");
        check(
            "<p><u>a</u> <ins>b</ins> <small>c</small> <strike>d</strike></p>",
            "<u>a</u> <u>b</u> <small>c</small> ~~d~~",
        );
        check(
            "<p><strong>a </strong><strong>b<b>c</b></strong> <em>d</em><i>e</i> <s>f</s><del>g</del></p>",
            "**a bc** *de* ~~fg~~",
        );
        check(
            "<p><code>a<br/>b  c</code> <code>d</code><tt>e</tt> <code> f</code> <code>g<a href=\"https://x.y/\">h</a></code></p>",
            "`a`\n`b  c` `de` ` f` `g`[`h`](https://x.y/)",
        );
        check("<p>x<sup>2</sup>, H<sub>2</sub>O, <code>a`b</code></p>", "x<sup>2</sup>, H<sub>2</sub>O, ``a`b``");
        check("plain <strong>text</strong>", "plain **text**");
        check("<div><p>a</p><div>b</div></div><span><p>c</p></span>", "a\n\nb\n\nc");
        check("<p># snake_case *kept* 1. as | is</p>", "\\# snake_case \\*kept* 1. as | is");
        check("", "");
    }

    /// The editor of Confluence stores a line through a text as a style.
    #[test]
    fn a_line_through_or_under_a_text_can_be_a_style() {
        let line = |name: &str, line: &str, text: &str| {
            format!("<{name} style=\"color: inherit; text-decoration: {line};\">{text}</{name}>")
        };
        for (body, expected) in [
            (line("span", "line-through", "a"), "~~a~~"),
            (line("span", " underline line-through solid", "a"), "~~<u>a</u>~~"),
            (line("p", "line-through", "a <del>b</del>"), "~~a b~~"),
            (line("strong", "line-through", "a"), "**~~a~~**"),
            (format!("<h2>{}</h2>", line("div", "underline", "a")), "## <u>a</u>"),
            (line("span", "none", "a"), "a"),
        ] {
            let text = convert(&body).expect("Markdown").text;
            assert_eq!(text, expected, "from {body}");
        }
    }

    #[test]
    fn lists() {
        check(
            "<ul><li>a<ul><li>b</li></ul></li><li><p>c</p><p>d</p></li></ul><ol start=\"3\"><li>x</li><li>y<ul><li>z</li></ul></li></ol>",
            "- a\n\n  - b\n\n- c\n\n  d\n\n3. x\n4. y\n   - z",
        );
        check("<ul><li>a</li><ul><li>b</li></ul></ul>", "- a\n  - b");
        check(
            "<ac:task-list>\n<ac:task><ac:task-id>1</ac:task-id><ac:task-status>complete</ac:task-status><ac:task-body>a</ac:task-body></ac:task>\n<ac:task><ac:task-id>2</ac:task-id><ac:task-status>incomplete</ac:task-status><ac:task-body><p>b</p></ac:task-body></ac:task></ac:task-list>",
            "- [x] a\n- [ ] b",
        );
        check("<ul><li>a<pre>x\n  y</pre></li></ul>", "- a\n  ```\n  x\n    y\n  ```");
        check("<ul><li><p>a</p></li><li><p>b</p></li></ul>", "- a\n\n- b");
        check("<ul><li><p>a</p><ul><li>b</li></ul></li></ul>", "- a\n\n  - b");
        check("<ul><li>a</li><li>b<hr/>c</li></ul>", "- a\n- b\n  ***\n  c");
    }

    /// The parser takes all items for paragraphs if there is a blank line between two blocks of one.
    #[test]
    fn lists_with_a_blank_line_in_an_item() {
        check("<ul><li>a</li><li>b<p>c</p></li><li>d</li></ul>", "- a\n\n- b\n\n  c\n\n- d");
        check("<ul><li>a<table/></li><li>b <ul> c</ul></li></ul>", "- a\n\n- b\n\n  c");
        check("<ol><li>a</li><li>b<ul><li>c<p>d</p></li></ul></li></ol>", "1. a\n2. b\n   - c\n\n     d");
        check("<ul><li>a<pre>b\n\nc</pre></li><li>d</li></ul>", "- a\n  ```\n  b\n\n  c\n  ```\n- d");
        // An item without text says nothing about the others.
        check("<ul><li></li><li>a</li></ul>", "-\n- a");
        check("<ul><li></li><li><p></p></li></ul>", "-\n-");
        check("<ul><li><br/></li><li><p>a</p></li><li><p>b</p></li></ul>", "-\n\n- a\n\n- b");
    }

    /// Between two `---` the text would be the properties of the file, which a viewer does not show.
    #[test]
    fn a_line_at_the_start_begins_no_properties() {
        check("<hr/><p>a: b</p><hr/><p>c</p>", "***\n\na: b\n\n---\n\nc");
        check("<p>a</p><hr/>", "a\n\n---");
    }

    /// Without a blank line or a marker of another kind, the parser takes them for one block.
    #[test]
    fn blocks_next_to_each_other() {
        check("<ul><li>a</li></ul><ul><li>b</li></ul><div><ul><li>c</li></ul></div>", "- a\n\n* b\n\n- c");
        check("<ol><li>a</li></ol><ol><li>b</li></ol>", "1. a\n\n1) b");
        check("<ol start=\"999999999\">\n<li>a</li>\n</ol>", "999999999. a");
        check("<ol start=\"999999999\"><li>a</li><li>b</li></ol>", "1. a\n2. b");
        check("<ol start=\"18446744073709551615\"><li>a</li></ol>", "1. a");
        check("<ol><li>a</li></ol><ol start=\"2\"><li>b</li></ol>", "1. a\n2. b");
        check(
            "<ac:task-list><ac:task><ac:task-body>a</ac:task-body></ac:task></ac:task-list><ul><li>b</li></ul>",
            "- [ ] a\n\n* b",
        );
        check("<ul><li><blockquote>a</blockquote>b</li></ul>", "-\n  > a\n\n  b");
    }

    #[test]
    fn a_text_is_no_link_to_an_attachment() {
        check(
            "<p>&lt;attachment:a.png&gt; &lt;attachment:a b&gt; &lt;attachment:&gt; &lt;a:b&gt;</p>",
            "\\<attachment:a.png> <attachment:a b> <attachment:> <a:b>",
        );
    }

    #[test]
    fn a_backtick_makes_no_code_with_one_in_an_address() {
        check("<p>a` <a href=\"https://x.y/`b\">https://x.y/`b</a></p>", "a\\` <https://x.y/`b>");
    }

    #[test]
    fn a_number_with_zeros_starts_no_list() {
        check("<p>a<br/>01. b<br/>02. c<br/>10. d</p>", "a\n01\\. b\n02. c\n10. d");
        check("<p>a<br/>01.</p>", "a\n01.");
    }

    #[test]
    fn a_text_between_footnotes_is_kept() {
        let anchor = |name: &str| {
            format!("<ac:structured-macro ac:name=\"anchor\"><ac:parameter>{name}</ac:parameter></ac:structured-macro>")
        };
        let link = |name: &str, text: &str| {
            format!("<ac:link ac:anchor=\"{name}\"><ac:link-body>{text}</ac:link-body></ac:link>")
        };
        let page = |text: &str| {
            let (from, to) = (anchor("fnref-1") + &link("fn-1", "[1]"), anchor("fn-1") + "b " + &link("fnref-1", "↩"));
            format!("<p>a{from}</p><hr/><ol>{text}<li><p>{to}</p></li></ol>")
        };
        check(&page(""), "a[^1]\n\n[^1]: b");
        assert!(convert(&page("c")).is_ok_and(|got| got.text.contains('c')));
    }

    #[test]
    fn a_code_in_a_link_starts_no_definition() {
        check("<p><a href=\"https://x.y\"><code>a]:b</code></a></p>", "[<code>a\\]:b</code>](https://x.y)");
        check("<p><a href=\"https://x.y\">^<code>a[b]:c</code></a></p>", "[\\^<code>a[b]:c</code>](https://x.y)");
    }

    #[test]
    fn a_text_with_formats_starts_no_footnote() {
        check("<p>[^a<strong>b</strong>]: c d</p>", "\\[^a**b**]: c d");
        check("<p>a<br/>[^<code>b</code>]: c</p>", "a\n\\[^`b`]: c");
        check("<p>[^a]: b</p><h1>[^a]: b</h1>", "\\[^a]: b\n\n# [^a]: b");
        check("<p>[^a <strong>b</strong>]: c d</p>", "[^a **b**]: c d");
        check("<p><a href=\"https://x.y\">^a]:</a><br/>[^a]: b</p>", "[\\^a\\]:](https://x.y)\n\\[^a]: b");
        check("<p><a href=\"https://x.y\">^see [1]: b</a></p>", "[^see [1]: b](https://x.y)");
    }

    #[test]
    fn a_tag_does_not_end_in_a_value() {
        check("<p>x &lt;foo a=\"&gt; b\"&gt;</p>", "x \\<foo a=\"> b\">");
        check("<p>&lt;foo a = '&gt;'&gt;<br/><strong>b</strong></p>", "\\<foo a = '>'>\n**b**");
        check(
            "<p>x &lt;your friend's name&gt; &lt;foo a=\"b\" c='d'&gt;</p>",
            "x <your friend's name> <foo a=\"b\" c='d'>",
        );
    }

    #[test]
    fn a_text_like_a_tag_starts_no_html() {
        check("<p>&lt;param name=\"x\"&gt; <strong>b</strong></p>", "\\<param name=\"x\"> **b**");
        check("<p>a<br/>&lt;/frame&gt; &lt;param&gt; <strong>b</strong></p>", "a\n\\</frame> <param> **b**");
        check("<p>&lt;param/x&gt; a</p><p>&lt;frame<strong>b</strong></p>", "<param/x> a\n\n<frame**b**");
    }

    #[test]
    fn a_mark_of_the_byte_order_starts_no_block() {
        check("<p>\u{feff}# a</p>", "&#65279;# a");
        check("<p>\u{feff}[a]: b.svg</p><p>\u{feff}![a]</p>", "&#65279;[a]: b.svg\n\n\u{feff}![a]");
    }

    #[test]
    fn items_that_start_with_a_block() {
        check("<ul><li><ul><li>a</li></ul></li></ul>", "-\n  - a");
        check("<ol><li><pre>a</pre></li><li><hr/></li></ol>", "1.\n   ```\n   a\n   ```\n2.\n   ***");
        check(
            "<ac:task-list><ac:task><ac:task-status>complete</ac:task-status><ac:task-body><pre>a</pre></ac:task-body></ac:task></ac:task-list>",
            "- [x]\n  ```\n  a\n  ```",
        );
        check("<ul><li>a<ul><li><ul><li>b</li></ul></li></ul></li></ul>", "- a\n\n  -\n    - b");
    }

    fn macro_of(name: &str, inner: &str) -> String {
        format!(
            "<ac:structured-macro ac:name=\"{name}\" ac:schema-version=\"1\" ac:macro-id=\"u\">{inner}</ac:structured-macro>"
        )
    }

    #[test]
    fn code() {
        let body = |code: &str| format!("<ac:plain-text-body>{code}</ac:plain-text-body>");
        let java = "<ac:parameter ac:name=\"language\">java</ac:parameter><ac:parameter ac:name=\"linenumbers\">true</ac:parameter>";
        check(
            &macro_of("code", &format!("{java}{}", body("<![CDATA[int  a;\n\n  b &amp; <c>\n]]>"))),
            "```java\nint  a;\n\n  b &amp; <c>\n```",
        );
        check(&macro_of("code", &body("<![CDATA[a]]]]><![CDATA[>b]]>")), "```\na]]>b\n```");
        check(&macro_of("noformat", &body("<![CDATA[```\nx\n```]]>")), "````\n```\nx\n```\n````");
        check(&macro_of("code", &body("<![CDATA[a  \n\n]]>")), "```\na  \n```");
        check(
            &macro_of(
                "info",
                &format!("<ac:rich-text-body>{}</ac:rich-text-body>", macro_of("code", &body("a  \n b"))),
            ),
            "> [!note]\n> ```\n> a  \n>  b\n> ```",
        );
        check(&macro_of("code", java), "```java\n\n```");
        let titled = format!("<ac:parameter ac:name=\"title\">a.sh</ac:parameter>{}", body("<![CDATA[ls]]>"));
        check_lost(&macro_of("code", &titled), "**a.sh**\n\n```\nls\n```", &[("code title", 1)]);
        check("<pre>a  b\n<strong>c</strong><br/>d</pre>", "```\na  b\nc\nd\n```");
        let same = "<a href=\"https://x.y/\">https://x.y/</a>";
        let links = format!("<pre>{same} <a href=\"https://x.y/\">a</a><img src=\"https://x.y/a.png\"/></pre>");
        check_lost(&links, "```\nhttps://x.y/ a\n```", &[("image in code", 1), ("link in code", 1)]);
        // The server takes it as the language of `code` only.
        let unnamed = "<ac:parameter ac:name=\"\">java</ac:parameter><ac:plain-text-body>a</ac:plain-text-body>";
        check(&macro_of("code", unnamed), "```java\na\n```");
        check(&macro_of("noformat", unnamed), "```\na\n```");
    }

    /// The style "preformatted" of the editor takes a mention, a link to a page, a date or a status.
    #[test]
    fn what_the_server_draws_in_preformatted_text_is_text() {
        let page = "<ri:page ri:content-title=\"A *b*\"/>";
        let body = "<ac:plain-text-link-body><![CDATA[c]]></ac:plain-text-link-body>";
        let status =
            "<ac:parameter ac:name=\"colour\">Red</ac:parameter><ac:parameter ac:name=\"title\">DONE</ac:parameter>";
        for (inside, expected, lost) in [
            (format!("<ac:link>{page}</ac:link>"), "A *b*", "link in code"),
            (format!("<ac:link>{page}{body}</ac:link>"), "c", "link in code"),
            ("<ac:link><ri:user ri:username=\"kim\"/></ac:link>".to_owned(), "@kim", "link in code"),
            ("<time datetime=\"2026-12-27\"/>".to_owned(), "2026-12-27", "date"),
            (macro_of("status", status), "[macro status: colour=Red, title=DONE]", "macro status"),
            (
                macro_of("jira", "<ac:parameter ac:name=\"key\">A-1</ac:parameter>"),
                "[macro jira: key=A-1]",
                "macro jira",
            ),
            ("<ac:emoticon ac:name=\"tick\"/>".to_owned(), ":tick:", "emoticon"),
        ] {
            check_lost(&format!("<pre>a  {inside}\nb</pre>"), &format!("```\na  {expected}\nb\n```"), &[(lost, 1)]);
        }
    }

    /// The editor makes a link of what is selected, often with the space behind a word.
    #[test]
    fn the_text_of_a_link_in_preformatted_text_keeps_its_white_space() {
        let page = "<ri:page ri:content-title=\"P\"/>";
        for (body, expected) in [
            ("<ac:link-body>b </ac:link-body>", "ab c"),
            ("<ac:link-body>  b  =  1\n  d<br/></ac:link-body>", "a  b  =  1\n  d\nc"),
            ("<ac:plain-text-link-body><![CDATA[ b\n\td ]]></ac:plain-text-link-body>", "a b\n\td c"),
            ("<ac:link-body></ac:link-body>", "aPc"),
        ] {
            let page = format!("<pre>a<ac:link>{page}{body}</ac:link>c</pre>");
            check_lost(&page, &format!("```\n{expected}\n```"), &[("link in code", 1)]);
        }
    }

    #[test]
    fn only_a_link_in_code_has_its_text_in_one_element() {
        let time = "<time>b <ac:link-body>c</ac:link-body> d</time>";
        check_lost(&format!("<pre>a {time}</pre>"), "```\na b c d\n```", &[("ac:link-body", 1), ("date", 1)]);
    }

    /// An editor keeps the element that a pasted line of code has.
    #[test]
    fn a_block_in_code_is_a_line() {
        for (body, expected) in [
            ("<div>a</div><div>b</div>", "a\nb"),
            ("<div><div><span>a</span> 1</div><br/><div>  b</div></div>", "a 1\n\n  b"),
            ("<div>a</div><div><br/></div><div></div><div>b</div>c", "a\n\nb\nc"),
            ("<div>a\n</div>\n<div>b</div>", "a\n\nb"),
            ("a<p>b</p><p>c</p>", "a\nb\nc"),
            ("<ol><li><b>a</b></li><li>b</li></ol>", "a\nb"),
            ("<table><tbody><tr><td>a</td></tr><tr><td>b</td></tr></tbody></table>", "a\nb"),
        ] {
            let text = convert(&format!("<pre>{body}</pre>")).expect("Markdown").text;
            assert_eq!(text, format!("```\n{expected}\n```"), "from {body}");
        }
        check("<pre>a<span>b</span>c</pre>", "```\nabc\n```");
    }

    #[test]
    fn boxes_and_quotes() {
        let body = "<ac:rich-text-body><p>a</p><ul><li>b</li></ul></ac:rich-text-body>";
        for (name, kind) in [("info", "note"), ("note", "warning"), ("warning", "caution"), ("panel", "panel")] {
            check(&macro_of(name, body), &format!("> [!{kind}]\n> a\n>\n> - b"));
        }
        let titled = format!("<ac:parameter ac:name=\"title\">More</ac:parameter>{body}");
        check(&macro_of("expand", &titled), "> [!expand] More\n> a\n>\n> - b");
        check(&macro_of("tip", "<ac:parameter ac:name=\"title\">T</ac:parameter>"), "> [!tip] T");
        // Confluence documents the title of `expand` without a name.
        let unnamed = macro_of("expand", &format!("<ac:parameter ac:name=\"\">More</ac:parameter>{body}"));
        check(&unnamed, "> [!expand] More\n> a\n>\n> - b");
        check_lost(
            &format!("<table><tbody><tr><td>{unnamed}</td></tr></tbody></table>"),
            "|  |\n| --- |\n| [!expand] More<br>a<br>- b |",
            &[("expand in a table cell", 1), ("list in a table cell", 1)],
        );
        check("<blockquote><p>a</p><p>b</p></blockquote>", "> a\n>\n> b");
        check_lost(
            "<ac:layout><ac:layout-section ac:type=\"two_equal\"><ac:layout-cell><p>a</p></ac:layout-cell><ac:layout-cell><p>b</p></ac:layout-cell></ac:layout-section></ac:layout>",
            "a\n\nb",
            &[("layout", 1)],
        );
    }

    #[test]
    fn a_macro_without_a_body_is_in_the_notation() {
        let of = |parameters: &[(&str, &str)]| {
            let parameter =
                |(key, value): &(&str, &str)| format!("<ac:parameter ac:name=\"{key}\">{value}</ac:parameter>");
            macro_of("m", &parameters.iter().map(parameter).collect::<String>())
        };
        check(&format!("<p>{}</p>", macro_of("toc", "")), "[macro toc]");
        check(&format!("<h2>a {}: b</h2>", of(&[("a", "1")])), "## a [macro m: a=1]: b");
        // The editor makes a parameter without a name, which the server does not keep.
        check(&format!("{}: b", of(&[("a", "x"), ("", ""), ("b", "")])), "[macro m: a=x, b=]\\: b");
        check(
            &of(&[("q", "cf[1] in (a, b) AND c = \"*d_\" "), ("n", "2")]),
            "[macro m: q=cf[1] in (a, b) AND c = \"*d_\" , n=2]",
        );
        check(
            &of(&[("a", r#"~ "\"b\"" \[c\] \d\.\\|"#), ("b", r"\[^x\]")]),
            r#"[macro m: a=~ "\"b\"" \[c\] \d\.\\|, b=\[^x\]]"#,
        );
        let cell = |value: &str| format!("<table><tbody><tr><td>{}</td></tr></tbody></table>", of(&[("a", value)]));
        check(&cell(r"\d|c"), "|  |\n| --- |\n| [macro m: a=\\d\\|c] |");
        // The bar has the backslash there.
        check_lost(&cell(r"b\|c"), "|  |\n| --- |\n| \\[macro m: a=b\\\\\\|c] |", &[("macro m", 1)]);
        // In a link and in code there is none.
        let link = format!("<p><a href=\"https://x.y/\">{}</a> <code>{}</code></p>", of(&[]), of(&[]));
        check_lost(&link, "[\\[macro m\\]](https://x.y/) \\[macro m]", &[("macro m", 2)]);
    }

    #[test]
    fn a_text_like_a_macro_stays_one_whatever_is_behind_it() {
        check("<p>[macro a](b</p><p>c</p>", "\\[macro a](b\n\nc");
        check("<p>[macro a](b</p><p>(c)</p>", "\\[macro a](b\n\n(c)");
        check("<p>[macro a](b &lt;b&gt;</p><p>c</p>", "\\[macro a\\](b \\<b>\n\nc");
        // A bracket can follow.
        check("<p>[macro a](b <em>c</em>)</p>", "\\[macro a\\](b *c*)");
    }

    /// What reads as another macro is text.
    #[test]
    fn a_macro_that_the_notation_cannot_have_is_named() {
        let of = |parameters: &str| macro_of("m", parameters);
        let named = |value: &str| of(&format!("<ac:parameter ac:name=\"a\">{value}</ac:parameter>"));
        for (storage, expected) in [
            (of("<ac:parameter ac:name=\"\">b</ac:parameter>"), "[macro m: b]"),
            (named("b, c=d"), "\\[macro m: a=b, c=d]"),
            (named(" b"), "\\[macro m: a= b]"),
            (named("b]"), "\\[macro m: a=b]]"),
            (named("b\nc"), "\\[macro m: a=b c]"),
            (named("a\\"), "[macro m: a=a\\\\]"),
            (named("a\\]b"), "[macro m: a=a\\\\]b]"),
            (named("`"), "[macro m: a=`]"),
            (named("&lt;b&gt;"), "[macro m: a=\\<b>]"),
            (named("[b](c)"), "\\[macro m: a=[b\\](c)]"),
        ] {
            check_lost(&storage, expected, &[("macro m", 1)]);
        }
        let include =
            "<ac:parameter ac:name=\"\"><ac:link><ri:page ri:content-title=\"A b\" /></ac:link></ac:parameter>";
        check_lost(
            &format!("{}{}", macro_of("include", include), macro_of("include", include)),
            "[macro include: [A b](https://wiki.example.com/c/display/DEV/A+b)][macro include: [A b](https://wiki.example.com/c/display/DEV/A+b)]",
            &[("macro include", 2)],
        );
        check_lost(
            &macro_of("excerpt", "<ac:rich-text-body><p>a</p></ac:rich-text-body>"),
            "[macro excerpt]\n\na",
            &[("macro excerpt", 1)],
        );
        check_lost(
            &macro_of("html", "<ac:plain-text-body><![CDATA[<b>x</b>]]></ac:plain-text-body>"),
            "[macro html]\n\n```\n<b>x</b>\n```",
            &[("macro html", 1)],
        );
    }

    #[test]
    fn a_parameter_shows_the_resources_that_it_has() {
        let of = |inner: &str| macro_of("m", &format!("<ac:parameter ac:name=\"p\">{inner}</ac:parameter>"));
        for (inner, expected) in [
            ("<ri:attachment ri:filename=\"a.pdf\" />", "[a.pdf](attachment:a.pdf)"),
            (
                "<ri:attachment ri:filename=\"a.pdf\"><ri:page ri:content-title=\"B\" /></ri:attachment>",
                "[a.pdf](https://wiki.example.com/c/display/DEV/B#attachment:a.pdf)",
            ),
            ("<ri:url ri:value=\"https://x.y/?v=1\" />", "<https://x.y/?v=1>"),
            (
                "<ri:space ri:space-key=\"A\" /><ri:space ri:space-key=\"B\" />",
                "[A](https://wiki.example.com/c/display/A) [B](https://wiki.example.com/c/display/B)",
            ),
        ] {
            check_lost(&of(inner), &format!("[macro m: p={expected}]"), &[("macro m", 1)]);
        }
        let users = "<ri:user ri:userkey=\"2c92\" /><ri:user ri:username=\"kim\" />";
        check_lost(&of(users), "\\[macro m: p=@2c92 @kim]", &[("macro m", 1), ("user link", 2)]);
        let unknown = "<ri:shortcut ri:key=\"jira\" ri:parameter=\"A-1\" />";
        check_lost(&of(unknown), "\\[macro m: p=ri:shortcut jira A-1]", &[("macro m", 1), ("ri:shortcut", 1)]);
    }

    /// Confluence takes the values of the parameters for text of the heading, and has no text for a user.
    #[test]
    fn a_link_to_a_heading_with_a_macro() {
        let status = macro_of(
            "status",
            "<ac:parameter ac:name=\"colour\">Green</ac:parameter><ac:parameter ac:name=\"title\">A b</ac:parameter>",
        );
        let kim = "<ac:link><ri:user ri:username=\"kim\" /></ac:link>";
        for (heading, anchor, expected) in [
            (format!("a {status} c"), "aGreenAbc", "a [macro status: colour=Green, title=A b] c"),
            (format!("{}Top", macro_of("toc", "")), "Top", "[macro toc]Top"),
            (format!("By {kim} x"), "Byx", "By [~kim] x"),
        ] {
            let page = |to: &str| format!("<h2>{heading}</h2><p>{}</p>", link_to(to));
            check(&page(anchor), &format!("## {expected}\n\n[x](<#{expected}>)"));
        }
    }

    /// Pages that were last changed in Confluence 4 or 5 have it.
    #[test]
    fn a_parameter_without_a_name_has_two_forms() {
        for name in ["ac:default-parameter", "ac:parameter"] {
            let of = |macro_name: &str, inner: &str| {
                format!("<ac:macro ac:name=\"{macro_name}\"><{name}>{inner}</{name}></ac:macro>")
            };
            check(&format!("{}{}", of("anchor", "a"), link_to("a")), "{#a}[x](#a)");
            let page = "<ac:link><ri:page ri:content-title=\"A\" /></ac:link>";
            let link = "[macro include: [A](https://wiki.example.com/c/display/DEV/A)]";
            check_lost(&of("include", page), link, &[("macro include", 1)]);
        }
    }

    #[test]
    fn a_link_to_a_user_is_a_mention() {
        let user = |attribute: &str, value: &str| format!("<ac:link><ri:user ri:{attribute}=\"{value}\" /></ac:link>");
        let (kim, key) = (user("username", "kim"), user("userkey", "2c92"));
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        let convert = |storage: &str| {
            let name = |key: &str| match key {
                "2c92" => Some("Kim Lee".to_owned()),
                "2c93" => Some("a|b".to_owned()),
                _ => None,
            };
            let file: Files<'_> = &|_| None;
            storage_to_markdown(storage, &base, "DEV", file, &Macros::new(), &name, &THEME).expect("Markdown")
        };
        let two = format!("<p>{kim} a <strong>{key}</strong></p>");
        let got = convert(&two);
        assert_eq!((got.text.as_str(), got.lost.to_string().as_str()), ("[~kim] a **[~Kim Lee]**", ""));
        assert_eq!(got.users.into_iter().collect::<Vec<_>>(), ["Kim Lee", "kim"]);
        let empty = "<ac:link><ri:user ri:username=\"kim\" /> <ac:link-body> </ac:link-body></ac:link>";
        for (storage, expected, lost) in [
            // The key is the name that every user has.
            (&*user("userkey", "ff80"), "[~userkey:ff80]", ""),
            // `[~a|b]` is no mention, and the key goes to the same user.
            (&*user("userkey", "2c93"), "[~userkey:2c93]", ""),
            (empty, "[~kim]", ""),
            (&*user("username", "a|b"), "@a|b", "user link"),
            (&*user("username", "userkey:a"), "@userkey:a", "user link"),
            (&*user("username", ""), "@", "user link"),
            (&*format!("<a href=\"https://a.b\">a {kim}</a>"), "[a @kim](https://a.b)", "link in a link, user link"),
            (&*format!("<code>a {kim}</code>"), "`a `@kim", "user link"),
            (&*format!("[~kim] {kim}: a"), "\\[~kim] [~kim]: a", ""),
            ("<a href=\"https://a.b\">[~kim]</a>", "[\\[~kim\\]](https://a.b)", ""),
        ] {
            let got = convert(storage);
            assert_eq!((got.text.as_str(), got.lost.to_string().as_str()), (expected, lost), "{storage}");
        }
    }

    #[test]
    fn links() {
        let page = |space: &str, body: &str| {
            format!("<ac:link><ri:page {space}ri:content-title=\"Q&amp;A 1+1/노트\" />{body}</ac:link>")
        };
        let url = "https://wiki.example.com/c/display/DEV/Q%26A+1%2B1%2F%EB%85%B8%ED%8A%B8";
        check(&page("", ""), &format!("[Q&A 1+1/노트]({url})"));
        check("<ac:link ac:anchor=\"p\"></ac:link>", "[p](#p)");
        check(&page("", "<ac:link-body>a <strong>b</strong></ac:link-body>"), &format!("[a **b**]({url})"));
        check(
            &page("ri:space-key=\"~kim\" ", "<ac:plain-text-link-body><![CDATA[x]]></ac:plain-text-link-body>"),
            &format!("[x]({})", url.replace("DEV", "~kim")),
        );
        check("<ac:link ac:anchor=\"p 1\"><ac:link-body>x</ac:link-body></ac:link>", "[x](<#p 1>)");
        // The anchor of the server has the title of the page in it.
        check_lost(
            "<ac:link ac:anchor=\"p\"><ri:page ri:content-title=\"A\" /><ac:link-body>x</ac:link-body></ac:link>",
            "[x](https://wiki.example.com/c/display/DEV/A#p)",
            &[("place in another page", 1)],
        );
        check("<ac:link><ri:attachment ri:filename=\"a b.pdf\" /></ac:link>", "[a b.pdf](<attachment:a b.pdf>)");
        check_lost(
            "to <ac:link><ri:user ri:username=\"kim\" /><ac:link-body>Kim</ac:link-body></ac:link>",
            "to Kim",
            &[("user link", 1)],
        );
        check(
            "<p><a href=\"https://x.y/a?b=1&amp;c=2\">z</a> <a href=\"https://x.y/\">https://x.y/</a></p>",
            "[z](https://x.y/a?b=1&c=2) https://x.y/",
        );
        check("<p><a href=\"https://x.y/a_(b)\">z</a> <a>w</a></p>", "[z](<https://x.y/a_(b)>) w");
        check_lost(
            "<a href=\"https://x.y/\">a <a href=\"https://z.w/\">b</a> c</a>",
            "[a b c](https://x.y/)",
            &[("link in a link", 1)],
        );
        let same = |url: &str| format!("<a href=\"{url}\">{url}</a>");
        check(
            &format!("<p>{}를 ({0}) {}. {0}, {}</p>", same("https://x.y/a"), same("https://x.y/a*"), same("file:///a")),
            "<https://x.y/a>를 (https://x.y/a) <https://x.y/a*>. https://x.y/a, <file:///a>",
        );
    }

    /// A relative path in Markdown is a file beside it. A write reads no other file.
    #[test]
    fn relative_urls_start_at_the_page() {
        for (url, expected) in [
            ("/display/DEV/X", "https://wiki.example.com/display/DEV/X"),
            ("../a.svg", "https://wiki.example.com/c/a.svg"),
            ("a.svg", "https://wiki.example.com/c/pages/a.svg"),
            ("..\\a.svg", "https://wiki.example.com/c/a.svg"),
            (" ../a b.svg", "https://wiki.example.com/c/a%20b.svg"),
            ("//x.y/a.svg", "https://x.y/a.svg"),
            ("?pageId=1", "https://wiki.example.com/c/pages/viewpage.action?pageId=1"),
            ("https://x.y", "https://x.y"),
        ] {
            check(&format!("<a href=\"{url}\">a</a>"), &format!("[a]({expected})"));
            check(&format!("<img src=\"{url}\"/>"), &format!("![]({expected})"));
            check(&format!("<ac:image><ri:url ri:value=\"{url}\"/></ac:image>"), &format!("![]({expected})"));
        }
        check("<a href=\"#p\">a</a>", "[a](#p)");
    }

    #[test]
    fn an_image_that_is_not_of_the_web_is_text() {
        let address = &[("image address", 1)];
        for (url, text) in [
            ("file:///a.svg", "file:///a.svg"),
            ("FILE://host/share/a.svg", "FILE://host/share/a.svg"),
            (" file://a b/c.svg", "file://a b/c.svg"),
            ("ftp://x.y/a.svg", "ftp\\://x.y/a.svg"),
            ("C:\\a.svg", "C:\\a.svg"),
            ("smb://x.y/a.svg", "smb://x.y/a.svg"),
        ] {
            check_lost(&format!("<img src=\"{url}\"/>"), &format!("[image {text}]"), address);
            let image = format!("<ac:image><ri:url ri:value=\"{url}\"/></ac:image>");
            check_lost(&image, &format!("[image {text}]"), address);
        }
        check_lost(
            "<ac:image ac:alt=\"가 *나*\" ac:title=\"다\"><ri:url ri:value=\"file:///a.svg\"/></ac:image>",
            "[image file:///a.svg: alt=가 \\*나*, title=다]",
            address,
        );
        check_lost(
            "<a href=\"https://x.y/\"><img src=\"file:///a.svg\" title=\"다\"/></a>",
            "[[image file:///a.svg: title=다]](https://x.y/)",
            address,
        );
        check("<a href=\"file:///a.svg\">a</a> <a href=\"C:\\a.svg\">b</a>", "[a](file:///a.svg) [b](C:\\a.svg)");
        for url in ["HTTPS://x.y/a.svg", "http://a b/c.svg", "data:image/png;base64,iVBORw0KGgo="] {
            let expected = if url.contains(' ') { format!("![](<{url}>)") } else { format!("![]({url})") };
            check(&format!("<img src=\"{url}\"/>"), &expected);
        }
        check("<ac:image><ri:attachment ri:filename=\"a.png\"/></ac:image>", "![](attachment:a.png)");
    }

    /// `markdown_to_storage` knows an earlier heading only by its text, and the others by the anchor that they have on GitHub.
    #[test]
    fn links_to_headings_of_one_text() {
        let link = |anchor: &str| format!("<ac:link ac:anchor=\"{anchor}\"><ac:link-body>x</ac:link-body></ac:link>");
        check(
            &format!(
                "<h1>A <em>B</em>.</h1><h2>a b</h2><h2>A B.</h2><p>{} {} {}</p>",
                link("A B."),
                link("A B..1"),
                link("c.1")
            ),
            "# A *B*.\n\n## a b\n\n## A B.\n\n[x](<#A B.>) [x](#a-b-2) [x](#c.1)",
        );
    }

    #[test]
    fn images_that_have_a_file() {
        let attachment =
            |name: &str| format!("<ac:image ac:width=\"9\"><ri:attachment ri:filename=\"{name}\" /></ac:image>");
        let paths = [
            ("a.svg", "a.svg"),
            ("구조 도 (1).svg", "<구조 도 (1).svg>"),
            ("100%25 #1? &amp;amp;.svg", "<100%2525 %231%3F %26amp;.svg>"),
            ("&lt;a&gt;\\&#10;.svg", "%3Ca%3E%5C%0A.svg"),
            ("a.svg ", "a.svg%20"),
        ];
        for (name, path) in paths {
            let got = convert_with(&attachment(name), &|name| Some(format!("img/{name}"))).expect("Markdown");
            let expected = match path.strip_prefix('<') {
                Some(path) => format!("![|9](<img/{path})"),
                None => format!("![|9](img/{path})"),
            };
            assert_eq!(got.text, expected);
        }

        let got = convert_with(&attachment(" a  b.svg "), &|name| Some(name.to_owned())).expect("Markdown");
        assert_eq!(got.text, "![|9](<%20a  b.svg%20>)");

        // Neither an attachment of another page nor a link to one is an image of this page.
        let others = "<ac:image><ri:attachment ri:filename=\"a.svg\"><ri:page ri:content-title=\"B\" /></ri:attachment></ac:image>\
            <ac:image><ri:url ri:value=\"https://x.y/a.svg\" /></ac:image>\
            <ac:link><ri:attachment ri:filename=\"a.svg\" /></ac:link><ac:image><ri:attachment ri:filename=\"b.svg\" /></ac:image>";
        let got = convert_with(others, &|name| (name != "b.svg").then(|| "wrong".to_owned())).expect("Markdown");
        assert_eq!(
            got.text,
            "![](https://wiki.example.com/c/display/DEV/B#attachment:a.svg)![](https://x.y/a.svg)\
            [a.svg](attachment:a.svg)![](attachment:b.svg)"
        );
    }

    /// Each file is drawn from the block that is named like it, and has a title.
    fn drawn(storage: &str) -> (String, String, Vec<String>) {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\"><title>T</title></svg>";
        let block = |info: &str| CodeBlock { info: info.to_owned(), text: "a ``` b\n\n  c\n".to_owned() };
        let a = with_source(svg, &block("a")).expect("SVG");
        let b = with_source(svg, &block("b\\*&amp;`\nc")).expect("SVG");
        let files = [("a", a.as_str()), ("b", &b), ("plain", svg), ("changed", &a.replace("T<", "U<"))];
        let file = |name: &str| {
            let (_, content) = files.iter().find(|(known, _)| *known == name)?;
            Some(File { path: format!("{name}.svg"), content: content.as_bytes() })
        };
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        let got =
            storage_to_markdown(storage, &base, "DEV", &file, &Macros::new(), &|_| None, &THEME).expect("Markdown");
        (got.text, got.lost.to_string(), got.files.into_iter().collect())
    }

    /// Neither the size that a write gives the image nor the size that the image has by itself is a choice of anyone.
    #[test]
    fn the_size_of_a_large_drawing_is_not_lost() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1999.5\" height=\"1000\"/>";
        let svg = with_source(svg, &CodeBlock { info: "a".to_owned(), text: "b\n".to_owned() }).expect("SVG");
        let file = |_: &str| Some(File { path: "a.svg".to_owned(), content: svg.as_bytes() });
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        for (width, lost) in [("1000", ""), ("2000", ""), ("999", "image size"), ("1999", "image size")] {
            let image = format!("<ac:image ac:width=\"{width}\"><ri:attachment ri:filename=\"a.svg\"/></ac:image>");
            let got =
                storage_to_markdown(&image, &base, "DEV", &file, &Macros::new(), &|_| None, &THEME).expect("Markdown");
            assert_eq!((&*got.text, &*got.lost.to_string()), ("```a\nb\n```", lost), "{width}");
        }
    }

    #[test]
    fn an_image_with_a_code_block_is_one() {
        let image =
            |name: &str, more: &str| format!("<ac:image{more}><ri:attachment ri:filename=\"{name}\"/></ac:image>");
        let a = image("a", "");
        let check = |storage: &str, text: &str, lost: &str, files: &[&str]| {
            let files = files.iter().map(|name| (*name).to_owned()).collect();
            assert_eq!(drawn(storage), (text.to_owned(), lost.to_owned(), files), "{storage}");
        };
        let block = "````a\na ``` b\n\n  c\n````";
        for storage in [format!("<p>{a}</p>"), a.clone(), format!("<div><p>{a}<br /></p> </div>")] {
            check(&storage, block, "", &[]);
        }
        check(&format!("<p>x</p><p>{a}</p>{a}"), &format!("x\n\n{block}\n\n{block}"), "", &[]);
        check(&image("b", ""), "~~~ b\\\\*&amp;amp;`&#10;c\na ``` b\n\n  c\n~~~", "", &[]);
        let inside = block.replace("\n  c", "\n    c").replace("\na", "\n  a").replace("\n````", "\n  ````");
        check(
            &format!("<ul><li>x<p>{a}</p></li><li>{a}</li></ul>"),
            &format!("- x\n  {inside}\n-\n  {inside}"),
            "",
            &[],
        );

        for (more, lost) in [
            (" ac:width=\"40\" ac:alt=\"T\"", ""),
            (" ac:width=\"50\"", "image size"),
            (" ac:alt=\"U\"", "image text"),
            (" ac:title=\"T\"", "image text"),
            (" ac:align=\"center\"", "image layout"),
        ] {
            check(&image("a", more), block, lost, &[]);
        }

        check(&format!("<p>x {a}</p>"), "x ![](a.svg)", "", &["a"]);
        check(&format!("<p>{a}{a}</p>"), "![](a.svg)![](a.svg)", "", &["a"]);
        check(
            &format!("<table><tr><td>{a}</td></tr></table>{a}"),
            &format!("|  |\n| --- |\n| ![](a.svg) |\n\n{block}"),
            "",
            &["a"],
        );
        check(&format!("<p><a href=\"https://x.y/\">{a}</a></p>"), "[![](a.svg)](https://x.y/)", "", &["a"]);
        for name in ["plain", "changed"] {
            check(&image(name, ""), &format!("![]({name}.svg)"), "", &[name]);
        }
        // This page does not have the file, or not as an image.
        check(&image("other", ""), "![](attachment:other)", "", &[]);
        check("<ac:link><ri:attachment ri:filename=\"a\"/></ac:link>", "[a](attachment:a)", "", &[]);
        // Code does not show the image.
        let link = format!("<ac:link ac:anchor=\"x\"><ac:link-body>{a}</ac:link-body></ac:link>");
        check(&format!("<pre>a {link} b</pre>"), "```\na  b\n```", "link in code", &[]);
    }

    fn anchor(name: &str) -> String {
        macro_of("anchor", &format!("<ac:parameter ac:name=\"\">{name}</ac:parameter>"))
    }

    fn link_to(anchor: &str) -> String {
        format!("<ac:link ac:anchor=\"{anchor}\"><ac:link-body>x</ac:link-body></ac:link>")
    }

    /// A backslash does not keep `{#a}` a text where a link goes to `a`.
    #[test]
    fn text_like_an_anchor() {
        let lost = &[("text like an anchor", 1)];
        check_lost(&format!("<p>{{#a}} {{#b}} {}</p>", link_to("a")), "{#a} {#b} [x](#a)", lost);
        check("<p>{#a} {{#b}</p>", "{#a} {{#b}");
        for (text, name) in
            [("{#a&amp;b}", "a&b"), ("{#caf&eacute;}", "café"), ("{<![CDATA[#a]]>}", "a"), ("<span>{#</span>a}", "a")]
        {
            let link = link_to(&name.replace('&', "&amp;"));
            check_lost(&format!("<p>{text} {link}</p>"), &format!("{{#{name}}} [x](#{name})"), lost);
        }
        check(
            &format!("<p>{{#<strong>a</strong>}} <code>{{#a}}</code> {}</p>", link_to("a")),
            "{#**a**} `{#a}` [x](#a)",
        );
        let body = "<ac:plain-text-link-body><![CDATA[{#a}]]></ac:plain-text-link-body>";
        check_lost(&format!("<ac:link ac:anchor=\"a\">{body}</ac:link>"), "[{#a}](#a)", lost);
        check_lost(&format!("<p>{{#a}}{}{}</p>", anchor("a"), link_to("a")), "{#a}{#a}[x](#a)", lost);
    }

    /// The anchor is no part of what the heading says, but it is where it stays text.
    #[test]
    fn links_to_headings_with_an_anchor() {
        let heading = format!("<h2>{}Part A</h2>", anchor("p-1"));
        let lost = &[("anchor", 1)];
        check(
            &format!("{heading}{}{}", link_to("PartA"), link_to("p-1")),
            "## {#p-1}Part A\n\n[x](<#Part A>)[x](#p-1)",
        );
        check(
            &format!("<h2>Part A</h2>{heading}{}{}", link_to("PartA.1"), link_to("p-1")),
            "## Part A\n\n## {#p-1}Part A\n\n[x](#part-a-1)[x](#p-1)",
        );
        check_lost(&format!("{heading}{}", link_to("Part A")), "## {#p-1}Part A\n\n[x](<#{#p-1}Part A>)", lost);
        check_lost(
            &format!("<h2>Part A</h2>{heading}{}", link_to("PartA.1")),
            "## Part A\n\n## {#p-1}Part A\n\n[x](<#{#p-1}Part A>)",
            lost,
        );
    }

    #[test]
    fn a_link_without_a_name_goes_to_no_heading() {
        check_lost(
            &format!("<h2>{}</h2><p><a href=\"#\">b</a></p>", anchor("a")),
            "## {#a}\n\n[b](#)",
            &[("anchor", 1)],
        );
    }

    /// Without a link to it, `{#a}` is text when the page is written again.
    #[test]
    fn an_anchor_needs_a_link() {
        check(&format!("<p>{}a {}</p>", anchor("p 1"), link_to("p 1")), "{#p 1}a [x](<#p 1>)");
        check_lost(&format!("<h2>{}Part</h2>", anchor("p-1")), "## {#p-1}Part", &[("anchor", 1)]);
        check_lost(
            &format!("<p>{0}{0}{1} {2}</p>", anchor("a"), anchor("b"), link_to("b")),
            "{#a}{#a}{#b} [x](#b)",
            &[("anchor", 2)],
        );
        // `parse` takes the first brace for the end of the name.
        check_lost(&format!("<p>{} {}</p>", anchor("a}b"), link_to("a}b")), "{#a}b} [x](#a}b)", &[("anchor", 1)]);
    }

    #[test]
    fn images_and_signs() {
        check(
            "<ac:image ac:width=\"9\" ac:alt=\"Alt\"><ri:attachment ri:filename=\"a.png\" /></ac:image>",
            "![Alt|9](attachment:a.png)",
        );
        check(
            "<table><tbody><tr><td><img src=\"https://x.y/a.svg\" width=\"20.5px\"/></td></tr></tbody></table>",
            "|  |\n| --- |\n| ![\\|21](https://x.y/a.svg) |",
        );
        check(
            "<ac:image ac:title=\"Cap\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image>",
            "![](https://x.y/a.png \"Cap\")",
        );
        // This is the URL of a page.
        check_lost(
            "<ac:image><ri:attachment ri:filename=\"a.png\"><ri:page ri:content-title=\"B\" /></ri:attachment></ac:image>",
            "![](https://wiki.example.com/c/display/DEV/B#attachment:a.png)",
            &[("image of another page", 1)],
        );
        check("<img src=\"https://x.y/a.png\" alt=\"A\" title=\"T\"/>", "![A](https://x.y/a.png \"T\")");
        check_lost(
            "<p><ac:image ac:alt=\"A\" ac:width=\"9\"><ri:attachment ri:filename=\"a.png\" /><ac:caption><p>c <em>d</em></p></ac:caption></ac:image></p>",
            "![A|9](attachment:a.png)\nc *d*",
            &[("image caption", 1)],
        );
        check(
            "<a href=\"https://x.y/\"><ac:image><ri:attachment ri:filename=\"a.png\" /></ac:image></a>",
            "[![](attachment:a.png)](https://x.y/)",
        );
        check_lost(
            "<p><ac:emoticon ac:name=\"tick\" /> <time datetime=\"2026-12-25\" /></p>",
            ":tick: 2026-12-25",
            &[("date", 1), ("emoticon", 1)],
        );
    }

    /// Confluence shows the image of the id. The name is that of a sign that older versions have, often `blue-star`.
    #[test]
    fn an_emoticon_with_an_id_is_the_character() {
        for (attributes, expected) in [
            ("ac:name=\"blue-star\" ac:emoji-shortname=\":bulb:\" ac:emoji-id=\"1f4a1\"", "\u{1f4a1}"),
            ("ac:emoji-id=\"1f468-200d-1f4bb\" ac:name=\"man technologist\"", "\u{1f468}\u{200d}\u{1f4bb}"),
            ("ac:name=\"tick\" ac:emoji-id=\"atlassian-check_mark\"", ":tick:"),
            ("ac:name=\"smile\" ac:emoji-id=\"\"", ":smile:"),
            ("ac:name=\"smile\" ac:emoji-id=\"d800\"", ":smile:"),
            // No control character comes out of a page, and no line.
            ("ac:name=\"smile\" ac:emoji-id=\"1b-5b-32-4a\"", ":smile:"),
            ("ac:name=\"smile\" ac:emoji-id=\"61-a-23-20-62\"", ":smile:"),
        ] {
            check_lost(&format!("<ac:emoticon {attributes} />"), expected, &[("emoticon", 1)]);
        }
    }

    #[test]
    fn tables() {
        check(
            "<table><colgroup><col/></colgroup><thead><tr><th>A</th><th><p>B</p></th></tr></thead><tbody><tr><td>a|b</td><td><p>c</p><p>d</p></td></tr><tr><td/></tr></tbody></table>",
            "| A | B |\n| --- | --- |\n| a\\|b | c<br>d |\n|  |",
        );
        check("<table><tbody><tr><th>A</th><td>1</td></tr></tbody></table>", "|  |  |\n| --- | --- |\n| **A** | 1 |");
        check(
            "<table><tbody><tr><td><p>a<br/><br/>b</p></td><td><p>c<br/></p><p><br/></p>d</td></tr></tbody></table>",
            "|  |  |\n| --- | --- |\n| a<br><br>b | c<br><br>d |",
        );
        check_lost(
            &format!(
                "<table><tbody><tr><td>x<ul><li>a<ol><li>c</li></ol></li><li>b</li></ul></td><td><h2>d</h2><p><pre>e\n\n  `f|</pre></p></td><td>{}</td></tr></tbody></table>",
                macro_of(
                    "info",
                    "<ac:parameter ac:name=\"title\">g</ac:parameter><ac:rich-text-body><p>h</p></ac:rich-text-body>"
                )
            ),
            "|  |  |  |\n| --- | --- | --- |\n| x<br>- a<br>  1. c<br>- b | **d**<br>`e`<br><br>``  `f\\|`` | [!note] g<br>h |",
            &[
                ("code in a table cell", 1),
                ("heading in a table cell", 1),
                ("info in a table cell", 1),
                ("list in a table cell", 2),
            ],
        );
        check("<table><tbody></tbody></table><p>x</p>", "x");
        check_lost(
            "<table><tbody><tr><td><ul><li>a<ac:task-body>b</ac:task-body></li></ul></td></tr></tbody></table>",
            "|  |\n| --- |\n| - ab |",
            &[("ac:task-body", 1), ("list in a table cell", 1)],
        );
        check_lost(
            "<table><tbody><tr><th>A</th><th colspan=\"2\">B</th></tr><tr><td rowspan=\"2\">a</td><td>b</td><td>c</td></tr><tr><td>d</td><td>e</td></tr></tbody></table>",
            "| A | B |  |\n| --- | --- | --- |\n| a | b | c |\n|  | d | e |",
            &[("merged cell", 2)],
        );
        check(
            "<em><table><tbody><tr><th>A</th><td>1</td></tr></tbody></table></em>",
            "|  |  |\n| --- | --- |\n| _**A**_ | *1* |",
        );
    }

    /// A cell of Excel has the line through its text as a style of its own.
    #[test]
    fn a_line_through_a_cell_is_kept() {
        let cell =
            |name: &str, line: &str, text: &str| format!("<{name} style=\"text-decoration: {line};\">{text}</{name}>");
        let row = [
            cell("td", "line-through", "<p>a</p><p>b</p>"),
            cell("td", "underline", "c"),
            cell("th", "line-through", "d"),
            cell("td", "line-through", ""),
            "<td>e</td>".to_owned(),
        ];
        check(
            &format!("<table><tbody><tr>{}</tr></tbody></table>", row.concat()),
            "|  |  |  |  |  |\n| --- | --- | --- | --- | --- |\n| ~~a<br>b~~ | <u>c</u> | **~~d~~** |  | e |",
        );
    }

    /// A short body can have spans and short rows that make a table of any size.
    #[test]
    fn tables_with_too_many_cells_are_an_error() {
        let table = |first: &str, rows: &str| format!("<table><tbody><tr>{first}</tr>{rows}</tbody></table>");
        let (cells, rows) = ("<td/>".repeat(1_000), "<tr><td/></tr>".repeat(999));
        assert!(convert(&table(&cells, &rows)).is_ok());
        for storage in [
            table(&(cells + "<td/>"), &rows),
            table(&"<td colspan=\"1000\"/>".repeat(20), &"<tr><td/></tr>".repeat(50)),
            table("", &"<tr><td rowspan=\"1000\"/></tr>".repeat(1_001)),
            table(&"<td/>".repeat(100), &"<tr><td/></tr>".repeat(99)).repeat(101),
        ] {
            let error = convert(&storage).err();
            assert_eq!(error.as_deref(), Some("the tables have more than 1000000 cells"), "{}", &storage[..80]);
        }
    }

    #[test]
    fn columns_have_the_alignment_of_their_cells() {
        let cell = |align: &str, text: &str| format!("<td style=\"width: 1px; text-align: {align};\">{text}</td>");
        let row = |cells: &[String]| format!("<tr>{}</tr>", cells.concat());
        let table = |rows: &[String]| format!("<table><tbody>{}</tbody></table>", rows.concat());
        let all = row(&[cell("left", "a"), cell("center", "b"), cell("right", "c"), "<td>d</td>".to_owned()]);
        check(
            &table(&[all.clone(), all]),
            "|  |  |  |  |\n| :-- | :-: | --: | --- |\n| a | b | c | d |\n| a | b | c | d |",
        );
        // An empty cell loses nothing.
        let first = row(&[cell("center", "a"), "<td></td>".to_owned()]);
        let second = row(&["<td><p style=\"text-align: center;\">b</p></td>".to_owned(), cell("right", "c")]);
        let third = row(&["<td>d</td>".to_owned(), cell("right", "e")]);
        check_lost(
            &table(&[first, second, third]),
            "|  |  |\n| :-: | --: |\n| a |  |\n| b | c |\n| d | e |",
            &[("alignment", 1)],
        );
        check_lost("<p style=\"text-align: center;\">a</p><center>b</center>", "a\n\nb", &[("alignment", 2)]);
    }

    /// Confluence stores such bodies although they are not valid HTML.
    #[test]
    fn text_in_odd_places_is_kept() {
        check("<code><p>a</p><p>b <strong>c</strong></p></code>", "`a`\n\n`b `**`c`**");
        check("<p><code><span><p>a</p></span></code>b</p>", "`a`\n\nb");
        check(
            "<table><tbody><tr><td><code>a<p>b</p></code></td></tr></tbody></table>",
            "|  |\n| --- |\n| `a`<br>`b` |",
        );
        let plain = "<ac:plain-text-body><![CDATA[a\nb]]></ac:plain-text-body>";
        let rich = "<ac:rich-text-body><p>c</p></ac:rich-text-body>";
        check(&macro_of("panel", plain), "> [!panel]\n> ```\n> a\n> b\n> ```");
        check(&macro_of("code", &format!("{plain}{rich}")), "```\na\nb\n```\n\nc");
        let title = "<ac:parameter ac:name=\"title\">t</ac:parameter>";
        check_lost(
            &format!(
                "<table><tbody><tr><td>{}</td></tr></tbody></table>",
                macro_of("code", &format!("{title}{plain}{rich}"))
            ),
            "|  |\n| --- |\n| t<br>`a`<br>`b`<br>c |",
            &[("code in a table cell", 1)],
        );
        check(
            "<p><ac:link><ri:attachment ri:filename=\"a\" />\n b <strong>c</strong></ac:link></p>",
            "[b **c**](attachment:a)",
        );
        check(
            "<p>a<ac:link>\n<ri:attachment ri:filename=\"a\" />\n<ac:link-body>b</ac:link-body>\n</ac:link>c</p>",
            "a[b](attachment:a)c",
        );
        check(
            "<table><caption>Cap</caption>x<tbody>y<tr><td>a</td>z</tr></tbody></table>",
            "Cap\n\nx\n\ny\n\nz\n\n|  |\n| --- |\n| a |",
        );
        check("<ul>x<li>a</li><li>b<ul> c</ul></li>d<p>e</p></ul>", "x\n\n- a\n\n- b\n\n  c\n\n  d\n\n  e");
        check("<ol><li>a</li></ol><ol start=\"2\">b<br />c<li><hr /></li></ol>", "1. a\n\nb\nc\n\n2.\n   ***");
        check_lost("<p>v <time>t</time></p>", "v t", &[("date", 1)]);
        check("<dl><dt>T</dt><dd>D</dd></dl>x", "T\n\nD\n\nx");
        check(
            "<h2>a<table><tbody><tr><td>b</td></tr></tbody></table><p>c</p><p>d</p></h2>",
            "## a\n\n|  |\n| --- |\n| b |\n\n## c<br>d",
        );
        check(
            "<h2>a <b>b<p>c</p><ul><li>d</li></ul><p>e</p></b><code><p>f</p></code></h2>",
            "## a<br>**b<br>c**\n\n- **d**\n\n## **e**<br>`f`",
        );
        check("<h2><font><div>a</div></font></h2>", "## a");
    }

    #[test]
    fn what_has_no_markdown_is_counted() {
        check_lost(
            "<p><span style=\"color: red;\">a</span> <span style=\"background:#fff\">b</span> <span style=\"font-size:9px\">c</span> <font color=\"red\">d</font> <code><span style=\"color: red;\">e</span></code> <big>f</big> <mark>g</mark></p>",
            "a b c d `e` f <mark>g</mark>",
            &[("colour", 4), ("text size", 2)],
        );
        check_lost(
            "<p>a <span style=\"display:none\">b</span></p><div style=\"color: red; Display: NONE !important\">c</div>",
            "a b\n\nc",
            &[("colour", 1), ("hidden text", 2)],
        );
        check("<p style=\"display: block\">a</p>", "a");
        let code = |style: &str| format!("<p><code style=\"{style}\">a</code></p>");
        // As Confluence 9.2 stores what `THEME` gives.
        check(&code("padding: 2.0px 4.0px;background-color:var(--ds-background-neutral,#F1F2F4);"), "`a`");
        check_lost(&code("background-color: rgb(255,0,0);"), "`a`", &[("colour", 1)]);
        check_lost(&code("background-color: var(--ds-background-neutral,#F1F2F4);color: red"), "`a`", &[("colour", 1)]);
        let yellow = "background-color:var(--ds-background-accent-yellow-subtlest,#FFF7D6);";
        check(&format!("<p>a <span style=\"{yellow}\"><b>b</b></span></p>"), "a <mark>**b**</mark>");
        let more = format!("<p><span style=\"color: red;{yellow}\">a</span><b style=\"{yellow}\">b</b></p>");
        check_lost(&more, "<mark>a</mark>**b**", &[("colour", 2)]);
        let not_code = "<p><b style=\"background-color:var(--ds-background-neutral,#F1F2F4);\">a</b></p>";
        check_lost(not_code, "**a**", &[("colour", 1)]);
        check_lost(
            "<p>a<ac:inline-comment-marker ac:ref=\"u\">b</ac:inline-comment-marker></p>",
            "ab",
            &[("inline comment", 1)],
        );
        check_lost(
            "<p>a<ac:placeholder>Type here</ac:placeholder></p><style>p{}</style>",
            "a",
            &[("placeholder", 1), ("style", 1)],
        );
        check_lost("<ac:new-thing><p>a</p></ac:new-thing>", "a", &[("ac:new-thing", 1)]);
    }

    #[test]
    fn sizes_and_places_that_markdown_has_not_are_counted() {
        let image = |attributes: &str| format!("<ac:image {attributes}><ri:attachment ri:filename=\"a\" /></ac:image>");
        check(&image("ac:width=\"9\" ac:height=\"9\""), "![|9](attachment:a)");
        check_lost(&image("ac:height=\"250\""), "![](attachment:a)", &[("image size", 1)]);
        check_lost(&image("ac:align=\"center\""), "![](attachment:a)", &[("image layout", 1)]);
        check_lost(
            "<img src=\"https://x.y/a\" width=\"50%\" align=\"right\"/><img src=\"https://x.y/a\" height=\"9\"/>",
            "![](https://x.y/a)![](https://x.y/a)",
            &[("image layout", 1), ("image size", 2)],
        );
        check("<p style=\"margin-left: 0.0px;\">a</p><p style=\"text-align: left;\">b</p>", "a\n\nb");
        check_lost(
            "<p style=\"margin-left: 30.0px;\">a</p><h2 style=\"text-align: justify;\">b</h2>",
            "a\n\n## b",
            &[("alignment", 2)],
        );
        check_lost(
            "<table><tbody><tr><td style=\"text-align: justify;\">a</td><td><p align=\"justify\">b</p></td></tr></tbody></table>",
            "|  |  |\n| --- | --- |\n| a | b |",
            &[("alignment", 2)],
        );
    }

    /// The parser takes the sign of a list for text if there are 100 quotes, lists and items around it.
    #[test]
    fn a_list_that_is_too_deep_is_counted() {
        let lost = |levels: usize, inside: &str| {
            let storage = format!("{}{inside}{}", "<ul><li>a".repeat(levels), "</li></ul>".repeat(levels));
            convert(&storage).expect("Markdown").lost.to_string()
        };
        assert_eq!(lost(50, ""), "");
        assert_eq!(lost(52, ""), "deep list (2)");
        assert_eq!(lost(49, "<blockquote><ol><li>b</li></ol></blockquote>"), "");
        assert_eq!(lost(49, "<blockquote><blockquote><ol><li>b</li></ol></blockquote></blockquote>"), "deep list");
    }

    #[test]
    fn a_body_that_cannot_be_parsed_is_an_error() {
        for storage in ["<p>a", "<p>a</b>", "a &nosuch; b", "<p a=\"&nosuch;\">x</p>", &"<div>".repeat(100_000)] {
            assert!(convert(storage).is_err(), "{}", &storage[..storage.len().min(40)]);
        }
        for levels in [1_000, 100_000] {
            let deep = format!("{}x{}", "<div>".repeat(levels), "</div>".repeat(levels));
            assert!(convert(&deep).is_err(), "{levels}");
        }
    }
}
