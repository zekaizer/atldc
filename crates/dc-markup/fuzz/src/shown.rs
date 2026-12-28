//! What a reader sees of a body in storage format.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::check;
use crate::tree::{Element, Node};

/// A part of what a body shows. Two bodies with the same parts look the same.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// With the tags of its formats.
    Char(char, String),
    Space,
    Break,
    /// Something in a line without text, like an image.
    Thing(String),
    Code(String),
    /// Does not show, but a link goes there.
    Anchor(String),
    Start(String),
    End(String),
    /// Between two paragraphs of a list item, where the item can also have the text of one of them without `<p>`.
    Apart,
}

pub fn shown(nodes: &[Node]) -> Vec<Part> {
    let mut shown = Shown::default();
    nodes.iter().for_each(|node| add_links(node, &mut shown.links));
    shown.nodes(nodes, false);
    without_apart(shown.parts)
}

/// Adds the names of the anchors that links go to.
fn add_links(node: &Node, links: &mut HashSet<String>) {
    let Node::Element(element) = node else { return };
    let names =
        [element.attribute("ac:anchor").trim(), element.attribute("href").strip_prefix('#').unwrap_or_default()];
    links.extend(names.into_iter().filter(|name| !name.is_empty()).map(str::to_owned));
    element.children.iter().for_each(|node| add_links(node, links));
}

#[derive(Default)]
struct Shown {
    /// The names in the links to this page.
    links: HashSet<String>,
    parts: Vec<Part>,
    formats: Vec<String>,
    has_space: bool,
}

impl Shown {
    fn nodes(&mut self, nodes: &[Node], in_item: bool) {
        for node in nodes {
            match node {
                Node::Text(text) => self.text(text),
                Node::Element(element) => self.element(element, in_item),
            }
        }
    }

    fn formats(&self) -> String {
        let formats: BTreeSet<&str> = self.formats.iter().map(String::as_str).collect();
        formats.into_iter().collect::<Vec<_>>().join(" ")
    }

    fn text(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() {
                self.has_space = true;
            } else {
                let formats = self.formats();
                self.inline(Part::Char(c, formats));
            }
        }
    }

    /// The place of the last part that shows.
    fn last(&self) -> Option<usize> {
        self.parts.iter().rposition(|part| !matches!(part, Part::Anchor(_)))
    }

    fn inline(&mut self, part: Part) {
        let is_after = self.last().is_some_and(|last| matches!(self.parts[last], Part::Char(..) | Part::Thing(_)));
        if std::mem::take(&mut self.has_space) && is_after {
            self.parts.push(Part::Space);
        }
        self.parts.push(part);
    }

    fn block(&mut self, part: Part) {
        self.end_line();
        self.has_space = false;
        self.parts.push(part);
    }

    /// A break at the end of a block does not show.
    fn end_line(&mut self) {
        while let Some(last) = self.last()
            && self.parts[last] == Part::Break
        {
            self.parts.remove(last);
            self.has_space = true;
        }
    }

    fn element(&mut self, element: &Element, in_item: bool) {
        // White space in an attribute is that of one line, and has no meaning in an anchor.
        let attributes = || {
            let words = |name: &str, value: &str| {
                let space = if name == "ac:anchor" { "" } else { " " };
                value.split_whitespace().collect::<Vec<_>>().join(space)
            };
            // The style of code is from the theme.
            let own = element.attributes.iter().filter(|(name, _)| element.name != "code" || name != "style");
            let attributes = own.map(|(name, value)| (name, words(name, value)));
            let attributes =
                attributes.filter(|(_, value)| !value.is_empty()).map(|(name, value)| format!(" {name}={value:?}"));
            element.name.clone() + &attributes.collect::<String>()
        };
        match element.name.as_str() {
            "ac:link" if element.elements().any(|child| child.name == "ri:user") => {
                let formats = self.formats();
                self.inline(Part::Thing(format!("{:?} {formats}", element.children)));
            }
            "strong" | "em" | "del" | "u" | "sub" | "sup" | "small" | "span" | "code" | "a" | "ac:link" => {
                // The way back is after the end of a note.
                if element.attribute("ac:anchor").starts_with("fnref-") {
                    self.end_line();
                    // After a block without text it has a paragraph of its own.
                    while let Some(last) = self.last().filter(|last| self.parts[*last] == Part::Apart) {
                        self.parts.remove(last);
                        self.has_space = true;
                    }
                }
                let resource = element.elements().find(|child| child.name.starts_with("ri:"));
                self.formats.push(attributes() + &resource.map_or(String::new(), |child| format!("{child:?}")));
                self.nodes(&element.children, in_item);
                self.formats.pop();
            }
            "ac:image" => {
                let formats = self.formats();
                self.inline(Part::Thing(format!("{} {:?} {formats}", attributes(), element.children)));
            }
            "br" => {
                self.has_space = false;
                let is_after = |last: usize| matches!(self.parts[last], Part::Char(..) | Part::Thing(_) | Part::Break);
                if self.last().is_some_and(is_after) {
                    self.parts.push(Part::Break);
                }
            }
            "ac:structured-macro" => match element.attribute("ac:name") {
                "anchor" if self.links.contains(element.text().trim()) => {
                    self.parts.push(Part::Anchor(element.text().trim().to_owned()));
                }
                // The Markdown of one that no link goes to is text.
                "anchor" => self.text(&format!("{{#{}}}", element.text().trim())),
                "code" => {
                    let parts: Vec<String> = element.elements().map(Element::text).collect();
                    let [language, code] = &parts[..] else { panic!("code without its parts: {element:?}") };
                    // These would start an escape after the fence, and no language has them.
                    let language =
                        if language.is_empty() || language.contains(['`', '\\', '&']) { "text" } else { language };
                    // The server does not show empty lines around the code.
                    self.block(Part::Code(format!("{language} {:?}", code.trim_matches('\n'))));
                }
                _ if check::is_notation(element) => {
                    let formats = self.formats();
                    self.inline(Part::Thing(format!("{element:?} {formats}")));
                }
                _ => {
                    self.block(Part::Start(attributes()));
                    self.nodes(&element.children, false);
                    self.block(Part::End(element.name.clone()));
                }
            },
            "ac:task-id" | "ri:page" | "ri:attachment" | "ri:url" => {}
            "p" if in_item => {
                self.block(Part::Apart);
                self.nodes(&element.children, false);
                self.block(Part::Apart);
            }
            "ac:link-body" => self.nodes(&element.children, in_item),
            name => {
                self.block(Part::Start(attributes()));
                let start = self.parts.len();
                self.nodes(&element.children, matches!(name, "li" | "ac:task-body"));
                self.block(Part::End(name.to_owned()));
                // Nobody sees one of these without content, and the converters drop most of them.
                let can_go =
                    matches!(name, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "table" | "thead");
                let is_content = |part: &Part| match part {
                    Part::Start(name) => name == "hr",
                    part => matches!(part, Part::Char(..) | Part::Thing(_) | Part::Code(_)),
                };
                if can_go && !self.parts[start..].iter().any(is_content) {
                    self.parts.truncate(start - 1);
                    // What was around it is apart.
                    self.parts.push(Part::Apart);
                }
            }
        }
    }
}

/// Keeps an `Apart` only between two texts.
fn without_apart(parts: Vec<Part>) -> Vec<Part> {
    let mut kept: Vec<Part> = Vec::new();
    for part in parts {
        let is_text = |part: Option<&Part>| matches!(part, Some(Part::Char(..) | Part::Thing(_)));
        if part == Part::Apart && !is_text(kept.last()) {
            continue;
        }
        if kept.last() == Some(&Part::Apart) && !is_text(Some(&part)) {
            kept.pop();
        }
        kept.push(part);
    }
    kept
}

/// Where a letter is that a body has once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Place {
    pub formats: BTreeSet<&'static str>,
    pub blocks: Vec<String>,
    /// Whether it is in nothing that Markdown has no form for.
    pub is_plain: bool,
    /// Whether it is where Markdown has no blocks.
    in_line: bool,
}

/// A letter that stands for a piece of text: no converter changes one, and no format has it as a mark.
pub fn is_letter(c: char) -> bool {
    !c.is_ascii() && c.is_alphabetic()
}

/// The letters that the text of a body has once, in their order.
pub fn letters(nodes: &[Node]) -> Vec<(char, Place)> {
    let mut found = Vec::new();
    let start = Place { is_plain: true, ..Place::default() };
    nodes.iter().for_each(|node| find(node, &Element::default(), &start, &mut found));
    let mut counts: HashMap<char, usize> = HashMap::new();
    found.iter().for_each(|(c, _)| *counts.entry(*c).or_default() += 1);
    found.retain(|(c, _)| counts[c] == 1);
    found
}

const FORMATS: &[(&str, &str)] = &[
    ("strong", "strong"),
    ("b", "strong"),
    ("em", "em"),
    ("i", "em"),
    ("del", "del"),
    ("s", "del"),
    ("strike", "del"),
    ("u", "u"),
    ("ins", "u"),
    ("sub", "sub"),
    ("sup", "sup"),
    ("small", "small"),
    ("mark", "mark"),
    ("code", "code"),
    ("samp", "code"),
    ("kbd", "code"),
    ("tt", "code"),
];
const BOXES: &[&str] = &["info", "tip", "note", "warning", "panel", "expand"];

fn find(node: &Node, parent: &Element, place: &Place, found: &mut Vec<(char, Place)>) {
    let outer = parent.name.as_str();
    let macro_name = if matches!(outer, "ac:structured-macro" | "ac:macro") { parent.attribute("ac:name") } else { "" };
    let element = match node {
        // Only what these have in their own elements shows.
        Node::Text(_) if matches!(outer, "ac:structured-macro" | "ac:macro" | "ac:link" | "ac:image" | "ac:task") => {
            return;
        }
        Node::Text(text) => {
            // What is right in a list belongs to the item before it.
            let place =
                Place { is_plain: place.is_plain && !matches!(outer, "ul" | "ol" | "ac:task-list"), ..place.clone() };
            return found.extend(text.chars().filter(|c| is_letter(*c)).map(|c| (c, place.clone())));
        }
        Node::Element(element) => element,
    };
    let name = element.name.as_str();
    let is_shown = match outer {
        "ac:image" => name == "ac:caption",
        "ac:link" => matches!(name, "ac:link-body" | "ac:plain-text-link-body"),
        "ac:structured-macro" | "ac:macro" => match name {
            // Only the title of these has a form in Markdown.
            "ac:parameter" => {
                let has_form = macro_name == "code" || macro_name == "noformat" || BOXES.contains(&macro_name);
                let is_titled = parent.elements().any(|child| child.attribute("ac:name") == "title");
                let is_unnamed = element.attribute("ac:name").is_empty();
                !has_form
                    || element.attribute("ac:name") == "title"
                    || macro_name == "expand" && is_unnamed && !is_titled
            }
            _ => name.ends_with("-body"),
        },
        "ac:task" => name == "ac:task-body",
        _ => match name {
            "time" => element.attribute("datetime").is_empty(),
            "ac:placeholder" | "style" | "script" | "colgroup" | "col" => false,
            _ => !name.starts_with("ri:"),
        },
    };
    if !is_shown {
        return;
    }

    let mut place = place.clone();
    place.in_line |= outer == "a" || place.blocks.last().is_some_and(|block| block == "cell" || block.starts_with('h'));
    // On other elements the reader does not look for a line.
    if matches!(name, "span" | "p" | "div" | "del") {
        let lines = [("line-through", "del"), ("underline", "u"), ("yellow", "mark")];
        let lines = lines.iter().filter(|(line, _)| element.attribute("style").contains(line));
        place.formats.extend(lines.map(|(_, format)| *format));
    }
    let is_format = FORMATS.iter().find(|(known, _)| *known == name);
    let is_transparent = matches!(name, "p" | "div" | "center" | "span" | "font" | "br" | "a");
    let is_list = matches!(outer, "ul" | "ol");
    match name {
        _ if is_format.is_some() => place.formats.extend(is_format.map(|(_, format)| *format)),
        "a" => {
            let has_scheme = |scheme: &&str| element.attribute("href").starts_with(*scheme);
            if ["http:", "https:", "ftp:", "mailto:", "file:"].iter().any(|scheme| has_scheme(&scheme)) {
                place.formats.insert("link");
            } else if !element.attribute("href").is_empty() {
                place.is_plain = false;
            }
        }
        "li" if is_list => place.blocks.push("li".to_owned()),
        "ac:task-body" if outer == "ac:task" => place.blocks.push("li".to_owned()),
        "td" if outer == "tr" => place.blocks.push("cell".to_owned()),
        "blockquote" => place.blocks.push("quote".to_owned()),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => place.blocks.push(name.to_owned()),
        "ac:rich-text-body" if BOXES.contains(&macro_name) => place.blocks.push(macro_name.to_owned()),
        "ac:rich-text-body" if !macro_name.is_empty() => {}
        "ac:structured-macro" | "ac:task-list" | "ac:layout" | "ac:layout-section" | "ac:layout-cell" => {}
        "ul" | "ol" | "table" => {}
        "thead" | "tbody" if outer == "table" => {}
        "tr" if matches!(outer, "table" | "thead" | "tbody") => {}
        "ac:task" if outer == "ac:task-list" => {}
        _ => place.is_plain &= is_transparent,
    }
    // Where Markdown has only a line, a block in it is text.
    let is_misplaced = is_list && name != "li" || outer == "tr" && !matches!(name, "td" | "th");
    if is_misplaced || place.in_line && is_format.is_none() && !is_transparent {
        place.is_plain = false;
    }
    element.children.iter().for_each(|node| find(node, element, &place, found));
}
