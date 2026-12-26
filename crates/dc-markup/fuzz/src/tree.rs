//! The storage format as a tree, read without the code under test.

use quick_xml::Reader;
use quick_xml::escape::resolve_html5_entity;
use quick_xml::events::{BytesStart, Event};

#[derive(Debug, Clone)]
pub enum Node {
    Text(String),
    Element(Element),
}

#[derive(Debug, Default, Clone)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn attribute(&self, name: &str) -> &str {
        self.attributes.iter().find(|(known, _)| known == name).map_or("", |(_, value)| value)
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    pub fn text(&self) -> String {
        let text = self.children.iter().map(|node| match node {
            Node::Text(text) => text.clone(),
            Node::Element(element) => element.text(),
        });
        text.collect()
    }
}

/// `None` is a body that is not well-formed, or deeper than `deepest`.
pub fn parse(storage: &str, deepest: usize) -> Option<Vec<Node>> {
    if !storage.chars().all(is_xml) {
        return None;
    }
    let mut reader = Reader::from_str(storage);
    let mut open = vec![Element::default()];
    loop {
        let node = match reader.read_event().ok()? {
            Event::Start(tag) => {
                open.push(element(&tag)?);
                if open.len() > deepest + 1 {
                    return None;
                }
                continue;
            }
            Event::Empty(tag) => Node::Element(element(&tag)?),
            Event::End(_) => Node::Element(open.pop()?),
            Event::Text(text) => Node::Text(text.xml10_content().into_owned()),
            Event::CData(text) => Node::Text(text.xml10_content().into_owned()),
            Event::GeneralRef(entity) => Node::Text(match entity.resolve_char_ref().ok()? {
                Some(character) => Some(character).filter(|c| is_xml(*c))?.to_string(),
                None => resolve_html5_entity(&entity.xml10_content())?.to_owned(),
            }),
            Event::Eof => break,
            _ => continue,
        };
        open.last_mut()?.children.push(node);
    }
    let root = open.pop()?;
    open.is_empty().then_some(root.children)
}

fn element(tag: &BytesStart<'_>) -> Option<Element> {
    let mut attributes = Vec::new();
    for attribute in tag.attributes() {
        let attribute = attribute.ok()?;
        let value = quick_xml::escape::unescape_with(&attribute.value, resolve_html5_entity).ok()?.into_owned();
        attributes.push((attribute.key.as_ref().to_owned(), value));
    }
    Some(Element { name: tag.name().as_ref().to_owned(), attributes, children: Vec::new() })
}

fn is_xml(c: char) -> bool {
    (c >= ' ' || matches!(c, '\t' | '\r' | '\n')) && !matches!(c, '\u{fffe}' | '\u{ffff}')
}
