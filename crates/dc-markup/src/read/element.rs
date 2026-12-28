//! The elements of a body in the storage format.

use std::ops::{Deref, Range};

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_html5_entity;
use quick_xml::events::{BytesStart, Event};

use crate::model::{Align, Kind, Macro, Style};
use crate::parse::is_notation;

pub enum Node {
    Text(Text),
    Element(Element),
}

impl Node {
    pub fn place(&self) -> &Range<usize> {
        match self {
            Node::Text(text) => &text.place,
            Node::Element(element) => &element.place,
        }
    }

    pub fn is_blank(&self) -> bool {
        matches!(self, Node::Text(text) if text.trim().is_empty())
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Node::Text(_) => self.is_blank(),
            Node::Element(element) => {
                matches!(element.name.as_str(), "ac:link-body" | "ac:plain-text-link-body")
                    && element.children.iter().all(Node::is_blank)
            }
        }
    }

    pub fn is_block(&self) -> bool {
        let Node::Element(element) = self else { return false };
        if let Some(name) = element.macro_name() {
            return is_code(name)
                || is_box(name)
                || element.child("ac:rich-text-body").or(element.child("ac:plain-text-body")).is_some();
        }
        if !matches!(element.block_kind(), BlockKind::Group) {
            return true;
        }
        match element.name.as_str() {
            "p" | "div" | "dl" | "dt" | "dd" | "center" | "caption" | "ac:layout" => true,
            "a" | "ac:link" | "ac:image" | "ac:placeholder" => false,
            _ => element.children.iter().any(Node::is_block),
        }
    }

    /// Whether the server makes the text of an element that is a part of a line.
    pub fn is_drawn(&self) -> bool {
        let Node::Element(element) = self else { return false };
        let is_macro = element.macro_name().is_some() && !self.is_block();
        is_macro || matches!(element.name.as_str(), "ac:link" | "ac:emoticon" | "time")
    }

    /// A page, a file, a user or another thing that a link, an image or a parameter names.
    pub fn is_resource(&self) -> bool {
        matches!(self, Node::Element(element) if element.name.starts_with("ri:"))
    }
}

pub struct Text {
    text: String,
    /// In the body, as the bytes of it.
    pub place: Range<usize>,
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

#[derive(Default)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// In the body, as the bytes of it.
    pub place: Range<usize>,
    /// What is between its tags. `None` is an element of one tag.
    pub inside: Option<Range<usize>>,
}

impl Element {
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|element| element.name == name)
    }

    /// What it is as a block, if it is no macro.
    pub fn block_kind(&self) -> BlockKind {
        match self.name.as_str() {
            "h1" => BlockKind::Heading(1),
            "h2" => BlockKind::Heading(2),
            "h3" => BlockKind::Heading(3),
            "h4" => BlockKind::Heading(4),
            "h5" => BlockKind::Heading(5),
            "h6" => BlockKind::Heading(6),
            "ul" | "ol" | "ac:task-list" => BlockKind::List,
            "pre" => BlockKind::Code,
            "hr" => BlockKind::Rule,
            "blockquote" => BlockKind::Quote,
            "table" => BlockKind::Table,
            _ => BlockKind::Group,
        }
    }

    /// The one that has all of its content.
    pub fn only_child(&self) -> Option<&Element> {
        let mut shown = self.children.iter().filter(|node| !node.is_blank());
        match (shown.next(), shown.next()) {
            (Some(Node::Element(only)), None) => Some(only),
            _ => None,
        }
    }

    /// Where its content starts, if it can have one.
    pub fn start(&self) -> Option<usize> {
        self.inside.as_ref().map(|inside| inside.start)
    }

    /// All text inside, with its white space.
    pub fn text(&self) -> String {
        self.children
            .iter()
            .map(|node| match node {
                Node::Text(text) => text.to_string(),
                Node::Element(element) => element.text(),
            })
            .collect()
    }

    /// The name of the macro that this is.
    pub fn macro_name(&self) -> Option<&str> {
        matches!(self.name.as_str(), "ac:structured-macro" | "ac:macro")
            .then(|| self.attribute("ac:name").unwrap_or_default())
    }

    /// The older form of a macro has an element of its own for the parameter without a name.
    pub fn parameters(&self) -> impl Iterator<Item = &Element> {
        self.elements().filter(|child| matches!(child.name.as_str(), "ac:parameter" | "ac:default-parameter"))
    }

    pub fn parameter(&self, name: &str) -> Option<&Element> {
        self.parameters().find(|parameter| parameter.attribute("ac:name").unwrap_or_default() == name)
    }

    /// The parameters of a macro in the notation, if that can have all of them.
    pub fn notation(&self, name: &str) -> Option<Macro> {
        let text = |(key, parameter): (&str, &Element)| Some((key.to_owned(), parameter.only_text()?));
        let parameters = self.shown_parameters().map(text).collect::<Option<_>>()?;
        Some(Macro { name: name.to_owned(), parameters }).filter(is_notation)
    }

    /// `None` is an element with others in it.
    fn only_text(&self) -> Option<String> {
        self.elements().next().is_none().then(|| self.text())
    }

    /// The key and the element of each. The server drops an empty one without a key when somebody writes the page.
    pub fn shown_parameters(&self) -> impl Iterator<Item = (&str, &Element)> {
        self.parameters()
            .map(|p| (p.attribute("ac:name").unwrap_or_default(), p))
            .filter(|(key, p)| !key.is_empty() || !p.children.is_empty())
    }

    /// What a box or code shows above its body.
    pub fn title(&self) -> Option<&Element> {
        let unnamed = || self.parameter("").filter(|_| self.macro_name() == Some("expand"));
        self.parameter("title").or_else(unnamed)
    }

    /// The anchor that this links to, if it is on the same page.
    pub fn anchor_here(&self) -> Option<&str> {
        let is_here = self.name == "ac:link" && !self.elements().any(|child| child.name.starts_with("ri:"));
        self.attribute("ac:anchor").filter(|_| is_here)
    }

    pub fn has_code(&self) -> bool {
        matches!(self.name.as_str(), "code" | "samp" | "kbd" | "tt")
    }

    /// That of its tag.
    pub fn style(&self) -> Option<Style> {
        match self.name.as_str() {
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

    /// How its text is aligned.
    pub fn alignment(&self) -> Option<Align> {
        match self.text_align()? {
            "left" | "start" => Some(Align::Left),
            "center" => Some(Align::Center),
            "right" | "end" => Some(Align::Right),
            _ => None,
        }
    }

    pub fn text_align(&self) -> Option<&str> {
        match self.name.as_str() {
            "center" => Some("center"),
            _ => self.property("text-align").or(self.attribute("align")).map(str::trim),
        }
    }

    /// The value in its `style`.
    pub fn property(&self, name: &str) -> Option<&str> {
        let mut properties = self.attribute("style")?.split(';').filter_map(|rule| rule.split_once(':'));
        properties.find(|(known, _)| known.trim().eq_ignore_ascii_case(name)).map(|(_, value)| value)
    }
}

pub enum BlockKind {
    /// With its level.
    Heading(usize),
    List,
    Code,
    Rule,
    Quote,
    Table,
    /// Only what is in it is in the Markdown.
    Group,
}

/// Far more than an editor makes, and few enough for the stack.
const DEEPEST: usize = 200;

pub fn parse(storage: &str) -> Result<Vec<Node>, String> {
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

/// Of what is in a row, without the white space around it.
pub fn place_of(nodes: &[Node]) -> Option<Range<usize>> {
    let mut shown = nodes.iter().filter(|node| !node.is_blank());
    let first = shown.next()?;
    Some(first.place().start..shown.next_back().unwrap_or(first).place().end)
}

/// The macros that Markdown has as code.
pub fn is_code(name: &str) -> bool {
    matches!(name, "code" | "noformat")
}

/// The macros that `markdown_to_storage` makes from callouts.
fn is_box(name: &str) -> bool {
    Kind::of_macro(name).is_some()
}
