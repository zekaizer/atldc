use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_html5_entity;
use quick_xml::events::{BytesStart, Event};
use url::Url;
use url::form_urlencoded::byte_serialize;

use crate::model::pixels;
use crate::{Converted, Lost};

/// The Markdown of a Confluence page. An error is a body that is not well-formed or nested too deep.
///
/// Text is not escaped: the result is for reading, where `a_b` should stay `a_b`.
///
/// `base` is the URL of the server. `space` is that of the page: a link that names none means this one.
/// `file` gives the relative path of the file that has an image, by the name of the attachment, if there is such a file.
pub fn storage_to_markdown(
    storage: &str,
    base: &Url,
    space: &str,
    file: &dyn Fn(&str) -> Option<String>,
) -> Result<Converted, String> {
    let nodes = parse(storage)?;
    let mut writer = Writer { base, space, file, lost: Lost::default() };
    let text = writer.blocks(&nodes).join("\n\n");
    Ok(Converted { text, lost: writer.lost })
}

fn below(base: &Url, path: &[&str]) -> Url {
    let mut url = base.clone();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop_if_empty().extend(path);
    }
    url
}

enum Node {
    Text(String),
    Element(Element),
}

#[derive(Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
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

    /// All text inside, with its white space.
    fn text(&self) -> String {
        self.children
            .iter()
            .map(|node| match node {
                Node::Text(text) => text.clone(),
                Node::Element(element) => element.text(),
            })
            .collect()
    }

    fn is_macro(&self) -> bool {
        matches!(self.name.as_str(), "ac:structured-macro" | "ac:macro")
    }
}

/// Far more than an editor makes, and few enough for the stack.
const DEEPEST: usize = 200;

fn parse(storage: &str) -> Result<Vec<Node>, String> {
    let mut reader = Reader::from_str(storage);
    let mut open = vec![Element::default()];
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let closed = match event {
            Event::Start(tag) if open.len() > DEEPEST => {
                return Err(format!("<{}> is nested too deeply", tag.name().as_ref()));
            }
            Event::Start(tag) => {
                open.push(element(&tag)?);
                continue;
            }
            Event::Empty(tag) => Node::Element(element(&tag)?),
            Event::End(_) => Node::Element(open.pop().unwrap_or_default()),
            Event::Text(text) => Node::Text(text.xml10_content().into_owned()),
            Event::CData(text) => Node::Text(text.xml10_content().into_owned()),
            Event::GeneralRef(entity) => {
                let name = entity.xml10_content();
                let known = match entity.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(character) => Some(character.to_string()),
                    None => resolve_html5_entity(&name).map(str::to_owned),
                };
                Node::Text(known.ok_or_else(|| format!("unknown entity &{name};"))?)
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

fn element(tag: &BytesStart<'_>) -> Result<Element, String> {
    let mut attributes = Vec::new();
    for attribute in tag.attributes() {
        let attribute = attribute.map_err(|e| e.to_string())?;
        let value = attribute.normalized_value_with(XmlVersion::Implicit1_0, 1, resolve_html5_entity);
        attributes.push((attribute.key.as_ref().to_owned(), value.map_err(|e| e.to_string())?.into_owned()));
    }
    Ok(Element { name: tag.name().as_ref().to_owned(), attributes, children: Vec::new() })
}

fn is_block(node: &Node) -> bool {
    let Node::Element(element) = node else { return false };
    match element.name.as_str() {
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "pre" | "hr" | "blockquote" | "table"
        | "dl" | "dt" | "dd" | "center" | "caption" | "ac:task-list" | "ac:layout" => true,
        "a" | "ac:link" | "ac:image" | "ac:placeholder" => false,
        _ if element.is_macro() => element.child("ac:rich-text-body").or(element.child("ac:plain-text-body")).is_some(),
        _ => element.children.iter().any(is_block),
    }
}

struct Writer<'a> {
    base: &'a Url,
    space: &'a str,
    file: &'a dyn Fn(&str) -> Option<String>,
    lost: Lost,
}

impl Writer<'_> {
    fn blocks<'n>(&mut self, nodes: impl IntoIterator<Item = &'n Node>) -> Vec<String> {
        let mut blocks = Vec::new();
        let mut line = String::new();
        for node in nodes {
            match node {
                Node::Element(element) if is_block(node) => {
                    blocks.push(std::mem::take(&mut line));
                    blocks.extend(self.block(element));
                }
                _ => self.inline(&mut line, node),
            }
        }
        blocks.push(line);
        // Only the text between blocks has white space around it; code keeps its own inside the fence.
        blocks.iter().map(|block| block.trim().to_owned()).filter(|block| !block.is_empty()).collect()
    }

    fn block(&mut self, element: &Element) -> Vec<String> {
        self.note(element);
        let children = &element.children;
        match element.name.as_str() {
            name @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                let level = name[1..].parse().unwrap_or(1);
                let text = self.blocks(children).join(" ").replace('\n', " ");
                if text.is_empty() { vec![] } else { vec![format!("{} {text}", "#".repeat(level))] }
            }
            "ul" | "ol" | "ac:task-list" => vec![self.list(element)],
            "pre" => vec![fence("", &element.text())],
            "hr" => vec!["---".to_owned()],
            "blockquote" => vec![quote(&self.blocks(children).join("\n\n"))],
            "table" => self.table(element),
            _ if element.is_macro() => self.macro_block(element),
            _ => self.blocks(children),
        }
    }

    fn list(&mut self, list: &Element) -> String {
        let mut number: u64 = list.attribute("start").and_then(|start| start.parse().ok()).unwrap_or(1);
        let mut items: Vec<String> = Vec::new();
        for node in &list.children {
            let child = match node {
                Node::Element(child) if matches!(child.name.as_str(), "li" | "ac:task") => child,
                // Text or a list right inside a list belongs to the item before it.
                _ => {
                    let loose = self.blocks([node]).join("\n\n");
                    match items.last_mut() {
                        _ if loose.is_empty() => {}
                        Some(item) => *item += &format!("\n{}", indent(&loose, 2)),
                        None => items.push(loose),
                    }
                    continue;
                }
            };
            self.note(child);
            let (marker, body, task) = match child.name.as_str() {
                "li" if list.name == "ol" => (format!("{number}. "), child, ""),
                "li" => ("- ".to_owned(), child, ""),
                _ => {
                    let done = child.child("ac:task-status").is_some_and(|status| status.text().trim() == "complete");
                    let Some(body) = child.child("ac:task-body") else { continue };
                    ("- ".to_owned(), body, if done { "[x] " } else { "[ ] " })
                }
            };
            number += 1;
            let mut text = task.to_owned();
            for (index, block) in self.blocks(&body.children).iter().enumerate() {
                let tight =
                    block.starts_with("- ") || block.split_once(". ").is_some_and(|(n, _)| n.parse::<u64>().is_ok());
                text += if index == 0 {
                    ""
                } else if tight {
                    "\n"
                } else {
                    "\n\n"
                };
                text += block;
            }
            items.push(format!("{marker}{}", indent(&text, marker.len()).trim()));
        }
        items.join("\n")
    }

    fn table(&mut self, table: &Element) -> Vec<String> {
        // Confluence stores text and captions between the rows too. They go before the table.
        let (mut trs, mut outside) = (Vec::new(), Vec::new());
        sort_out(table, &mut trs, &mut outside);
        let mut blocks: Vec<String> = outside.into_iter().flat_map(|node| self.blocks([node])).collect();
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut has_header = false;
        // For each column, how many more rows a cell from above covers.
        let mut covered: Vec<usize> = Vec::new();
        for row in trs {
            self.note(row);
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
                let span = |name| cell.attribute(name).and_then(|n| n.parse().ok()).unwrap_or(1).clamp(1, 1000);
                let (wide, high): (usize, usize) = (span("colspan"), span("rowspan"));
                if wide > 1 || high > 1 {
                    self.lost.add("merged cell");
                }
                let text = self.cell(cell);
                let bold = cell.name == "th" && !is_header && !text.is_empty() && !text.starts_with("**");
                for column in 0..wide {
                    covered.resize(covered.len().max(cells.len() + 1), 0);
                    covered[cells.len()] = high - 1;
                    cells.push(match (column, bold) {
                        (0, true) => format!("**{text}**"),
                        (0, false) => text.clone(),
                        _ => String::new(),
                    });
                }
            }
            for rows in covered.iter_mut().skip(cells.len()) {
                *rows = rows.saturating_sub(1);
            }
            rows.push(cells);
        }
        let width = covered.len();
        if width == 0 {
            return blocks;
        }
        if !has_header {
            rows.insert(0, Vec::new());
        }
        rows.insert(1, vec!["---".to_owned(); width]);
        let line = |mut cells: Vec<String>| {
            cells.resize(width, String::new());
            format!("| {} |", cells.join(" | "))
        };
        blocks.push(rows.into_iter().map(line).collect::<Vec<_>>().join("\n"));
        blocks
    }

    /// A cell is one line in Markdown.
    fn cell(&mut self, cell: &Element) -> String {
        let text = self.blocks(&cell.children).join("\n").replace('|', "\\|");
        text.lines().filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("<br>")
    }

    fn inline(&mut self, out: &mut String, node: &Node) {
        let element = match node {
            Node::Text(text) => return push(out, &collapse(text)),
            Node::Element(element) => element,
        };
        if is_block(node) {
            return push(out, &self.block(element).join("\n"));
        }
        self.note(element);
        let attribute = |name| element.attribute(name).unwrap_or_default();
        match element.name.as_str() {
            "strong" | "b" => self.mark(out, element, "**"),
            "em" | "i" => self.mark(out, element, "*"),
            "del" | "s" => self.mark(out, element, "~~"),
            "code" | "samp" | "kbd" | "tt" => push(out, &code_span(&element.text())),
            name @ ("sup" | "sub") => {
                let text = self.line(&element.children);
                push(out, &format!("<{name}>{text}</{name}>"));
            }
            "br" => {
                out.truncate(out.trim_end_matches(' ').len());
                out.push('\n');
            }
            "a" => {
                let label = self.line(&element.children);
                let target = attribute("href");
                push(out, &if target.is_empty() { label } else { link(&label, target) });
            }
            "ac:link" => {
                let text = self.page_link(element);
                push(out, &text);
            }
            "img" => push(out, &image(attribute("alt"), attribute("width"), attribute("src"))),
            "ac:image" => {
                let target = self.image_file(element).unwrap_or_else(|| self.resource(element).1);
                let caption = element.child("ac:caption").map(|caption| self.line(&caption.children));
                let label = caption.as_deref().or(element.attribute("ac:title")).unwrap_or(attribute("ac:alt"));
                push(out, &image(label, attribute("ac:width"), &target));
            }
            "ac:emoticon" => push(out, &format!(":{}:", attribute("ac:name"))),
            "time" if !attribute("datetime").is_empty() => push(out, attribute("datetime")),
            "ac:placeholder" | "style" | "script" => {}
            _ if element.is_macro() => {
                let text = self.macro_inline(element);
                push(out, &text);
            }
            _ => element.children.iter().for_each(|child| self.inline(out, child)),
        }
    }

    /// Inline content on one line.
    fn line(&mut self, nodes: &[Node]) -> String {
        let mut out = String::new();
        nodes.iter().for_each(|node| self.inline(&mut out, node));
        out.trim().replace('\n', " ")
    }

    /// Markdown needs the marks next to the text, so white space inside moves outside.
    fn mark(&mut self, out: &mut String, element: &Element, mark: &str) {
        let mut inner = String::new();
        element.children.iter().for_each(|node| self.inline(&mut inner, node));
        let text = inner.trim();
        if text.is_empty() {
            return push(out, &inner);
        }
        let start = inner.len() - inner.trim_start().len();
        push(out, &inner[..start]);
        push(out, &format!("{mark}{text}{mark}"));
        push(out, &inner[start + text.len()..]);
    }

    fn page_link(&mut self, element: &Element) -> String {
        let label = element.elements().find_map(|child| match child.name.as_str() {
            "ac:link-body" => Some(self.line(&child.children)),
            "ac:plain-text-link-body" => Some(child.text()),
            _ => None,
        });
        let (name, mut target) = self.resource(element);
        if let Some(anchor) = element.attribute("ac:anchor") {
            target += &format!("#{anchor}");
        }
        let label = label.filter(|label| !label.is_empty()).unwrap_or(name);
        if target.is_empty() { label } else { link(&label, &target) }
    }

    /// The name and the target of what a link or an image points at. A user has no target.
    fn resource(&mut self, holder: &Element) -> (String, String) {
        let Some(resource) = holder.elements().find(|child| child.name.starts_with("ri:")) else {
            return (String::new(), String::new());
        };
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
            "ri:url" => (attribute("ri:value"), attribute("ri:value")),
            "ri:space" => (space.to_owned(), below(self.base, &["display", space]).into()),
            "ri:content-entity" => {
                let id = attribute("ri:content-id");
                (id.clone(), format!("{}?pageId={id}", below(self.base, &["pages", "viewpage.action"])))
            }
            "ri:user" => {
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
    fn image_file(&self, element: &Element) -> Option<String> {
        let attachment = element.child("ri:attachment").filter(|attachment| attachment.elements().next().is_none())?;
        (self.file)(attachment.attribute("ri:filename")?).map(|path| relative_url(&path))
    }

    fn macro_block(&mut self, element: &Element) -> Vec<String> {
        let name = element.attribute("ac:name").unwrap_or_default();
        let body = element.child("ac:plain-text-body").map(Element::text);
        match name {
            "code" | "noformat" => {
                let title = self.parameter(element, "title").map(|title| format!("**{title}**"));
                let language = self.parameter(element, "language").unwrap_or_default();
                title.into_iter().chain([fence(&language, &body.unwrap_or_default())]).collect()
            }
            "info" | "tip" | "note" | "warning" | "panel" | "expand" => {
                let title = self.parameter(element, "title").map_or(String::new(), |title| format!(" {title}"));
                let inner = element.child("ac:rich-text-body").map(|body| self.blocks(&body.children).join("\n\n"));
                vec![quote(&format!("[!{name}]{title}\n{}", inner.unwrap_or_default()))]
            }
            _ => {
                let mut blocks = vec![self.macro_inline(element)];
                blocks.extend(body.map(|body| fence("", &body)));
                if let Some(body) = element.child("ac:rich-text-body") {
                    blocks.extend(self.blocks(&body.children));
                }
                blocks
            }
        }
    }

    fn macro_inline(&mut self, element: &Element) -> String {
        let name = element.attribute("ac:name").unwrap_or_default();
        match name {
            "status" => format!("[{}]", self.parameter(element, "title").unwrap_or_default()),
            "anchor" => format!("{{#{}}}", self.parameter(element, "").unwrap_or_default()),
            _ => {
                self.lost.add(&format!("macro {name}"));
                let parameters: Vec<String> = element
                    .elements()
                    .filter(|child| child.name == "ac:parameter")
                    .map(|parameter| {
                        let value = self.line(&parameter.children);
                        match parameter.attribute("ac:name").unwrap_or_default() {
                            "" => value,
                            key => format!("{key}={value}"),
                        }
                    })
                    .collect();
                let colon = if parameters.is_empty() { "" } else { ": " };
                format!("[macro {name}{colon}{}]", parameters.join(", "))
            }
        }
    }

    fn parameter(&mut self, element: &Element, name: &str) -> Option<String> {
        let mut parameters = element.elements().filter(|child| child.name == "ac:parameter");
        let found = parameters.find(|parameter| parameter.attribute("ac:name").unwrap_or_default() == name)?;
        Some(self.line(&found.children)).filter(|value| !value.is_empty())
    }

    /// Counts what is lost by showing only the content of `element`.
    fn note(&mut self, element: &Element) {
        let style = element.attribute("style").unwrap_or_default();
        let mut properties = style.split(';').filter_map(|rule| rule.split_once(':')).map(|(name, _)| name.trim());
        if properties.any(|name| matches!(name, "color" | "background-color"))
            || element.attribute("color").or(element.attribute("data-highlight-colour")).is_some()
        {
            self.lost.add("colour");
        }
        match element.name.as_str() {
            "ac:inline-comment-marker" => self.lost.add("inline comment"),
            "ac:placeholder" => self.lost.add("placeholder"),
            name @ ("style" | "script") => self.lost.add(name),
            "ac:structured-macro"
            | "ac:macro"
            | "ac:link"
            | "ac:image"
            | "ac:emoticon"
            | "ac:task-list"
            | "ac:task"
            | "ac:layout"
            | "ac:layout-section"
            | "ac:layout-cell" => {}
            name if name.contains(':') => self.lost.add(name),
            _ => {}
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

/// Appends without doubling the space where two pieces meet.
fn push(out: &mut String, piece: &str) {
    let joined = out.ends_with([' ', '\n']);
    out.push_str(if joined { piece.trim_start_matches(' ') } else { piece });
}

fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character.is_whitespace() {
            true if out.ends_with(' ') => {}
            true => out.push(' '),
            false => out.push(character),
        }
    }
    out
}

fn link(label: &str, target: &str) -> String {
    if label == target { target.to_owned() } else { bracket(label, target) }
}

fn bracket(label: &str, target: &str) -> String {
    match target.contains([' ', '(', ')']) {
        true => format!("[{label}](<{target}>)"),
        false => format!("[{label}]({target})"),
    }
}

/// A URL for the target of an image. The space stays, as `bracket` allows for it.
fn relative_url(path: &str) -> String {
    let mut url = String::new();
    for c in path.chars() {
        match c {
            '%' | '#' | '?' | '&' | '<' | '>' | '\\' | '\0'..='\x1f' => url += &format!("%{:02X}", u32::from(c)),
            _ => url.push(c),
        }
    }
    url
}

/// The width is in the form of Obsidian, which `markdown_to_storage` and `markdown_to_wiki` accept.
fn image(label: &str, width: &str, target: &str) -> String {
    let width = pixels(width).map_or(String::new(), |width| format!("|{width}"));
    format!("!{}", bracket(&format!("{label}{width}"), target))
}

fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

fn code_span(text: &str) -> String {
    let text = text.replace(['\n', '\r'], " ");
    match longest_ticks(&text) {
        _ if text.trim().is_empty() => text,
        0 => format!("`{text}`"),
        longest => {
            let ticks = "`".repeat(longest + 1);
            format!("{ticks} {text} {ticks}")
        }
    }
}

fn fence(language: &str, code: &str) -> String {
    let code = code.replace("\r\n", "\n");
    let ticks = "`".repeat(longest_ticks(&code).max(2) + 1);
    format!("{ticks}{language}\n{}\n{ticks}", code.strip_prefix('\n').unwrap_or(&code).trim_end())
}

fn quote(text: &str) -> String {
    text.trim_end().lines().map(|line| format!("> {line}").trim_end().to_owned()).collect::<Vec<_>>().join("\n")
}

fn indent(text: &str, width: usize) -> String {
    let pad = " ".repeat(width);
    let line = |line: &str| if line.is_empty() { String::new() } else { format!("{pad}{line}") };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(storage: &str) -> Result<Converted, String> {
        convert_with(storage, &|_| None)
    }

    fn convert_with(storage: &str, file: &dyn Fn(&str) -> Option<String>) -> Result<Converted, String> {
        storage_to_markdown(storage, &Url::parse("https://wiki.example.com/c").expect("URL"), "DEV", file)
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
        check("<h1>A</h1><h3>B <br/>b</h3><p>c</p><hr/><p></p><p>d</p>", "# A\n\n### B b\n\nc\n\n---\n\nd");
        check("<p>a\n  b&nbsp;&eacute;&amp;&#54620;&#x41;&lt;T&gt;</p>", "a b é&한A<T>");
        check("<p>a<strong> b </strong>c<em></em> <strong> </strong>d</p>", "a **b** c d");
        check("<p>a<br/> b</p>", "a\nb");
        check("<p>x<sup>2</sup>, H<sub>2</sub>O, <code>a`b</code></p>", "x<sup>2</sup>, H<sub>2</sub>O, `` a`b ``");
        check("plain <strong>text</strong>", "plain **text**");
        check("<div><p>a</p><div>b</div></div><span><p>c</p></span>", "a\n\nb\n\nc");
        check("<p># snake_case *kept* 1. as | is</p>", "# snake_case *kept* 1. as | is");
        check("", "");
    }

    #[test]
    fn lists() {
        check(
            "<ul><li>a<ul><li>b</li></ul></li><li><p>c</p><p>d</p></li></ul><ol start=\"3\"><li>x</li><li>y<ul><li>z</li></ul></li></ol>",
            "- a\n  - b\n- c\n\n  d\n\n3. x\n4. y\n   - z",
        );
        check("<ul><li>a</li><ul><li>b</li></ul></ul>", "- a\n  - b");
        check(
            "<ac:task-list>\n<ac:task><ac:task-id>1</ac:task-id><ac:task-status>complete</ac:task-status><ac:task-body>a</ac:task-body></ac:task>\n<ac:task><ac:task-id>2</ac:task-id><ac:task-status>incomplete</ac:task-status><ac:task-body><p>b</p></ac:task-body></ac:task></ac:task-list>",
            "- [x] a\n- [ ] b",
        );
        check("<ul><li>a<pre>x\n  y</pre></li></ul>", "- a\n\n  ```\n  x\n    y\n  ```");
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
        let titled = format!("<ac:parameter ac:name=\"title\">a.sh</ac:parameter>{}", body("<![CDATA[ls]]>"));
        check(&macro_of("code", &titled), "**a.sh**\n\n```\nls\n```");
        check("<pre>a  b\n<strong>c</strong></pre>", "```\na  b\nc\n```");
    }

    #[test]
    fn boxes_and_quotes() {
        let body = "<ac:rich-text-body><p>a</p><ul><li>b</li></ul></ac:rich-text-body>";
        check(&macro_of("info", body), "> [!info]\n> a\n>\n> - b");
        let titled = format!("<ac:parameter ac:name=\"title\">More</ac:parameter>{body}");
        check(&macro_of("expand", &titled), "> [!expand] More\n> a\n>\n> - b");
        check("<blockquote><p>a</p><p>b</p></blockquote>", "> a\n>\n> b");
        let status =
            "<ac:parameter ac:name=\"colour\">Green</ac:parameter><ac:parameter ac:name=\"title\">DONE</ac:parameter>";
        check(&format!("<p>It is {}.</p>", macro_of("status", status)), "It is [DONE].");
        check(
            &format!("<h2>{}Part</h2>", macro_of("anchor", "<ac:parameter ac:name=\"\">p-1</ac:parameter>")),
            "## {#p-1}Part",
        );
        check(
            "<ac:layout><ac:layout-section ac:type=\"two_equal\"><ac:layout-cell><p>a</p></ac:layout-cell><ac:layout-cell><p>b</p></ac:layout-cell></ac:layout-section></ac:layout>",
            "a\n\nb",
        );
    }

    #[test]
    fn a_macro_that_only_the_server_can_draw_is_named() {
        check_lost(
            &format!("<p>{}</p>", macro_of("toc", "<ac:parameter ac:name=\"maxLevel\">3</ac:parameter>")),
            "[macro toc: maxLevel=3]",
            &[("macro toc", 1)],
        );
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
    fn links() {
        let page = |space: &str, body: &str| {
            format!("<ac:link><ri:page {space}ri:content-title=\"Q&amp;A 1+1/노트\" />{body}</ac:link>")
        };
        let url = "https://wiki.example.com/c/display/DEV/Q%26A+1%2B1%2F%EB%85%B8%ED%8A%B8";
        check(&page("", ""), &format!("[Q&A 1+1/노트]({url})"));
        check(&page("", "<ac:link-body>a <strong>b</strong></ac:link-body>"), &format!("[a **b**]({url})"));
        check(
            &page("ri:space-key=\"~kim\" ", "<ac:plain-text-link-body><![CDATA[x]]></ac:plain-text-link-body>"),
            &format!("[x]({})", url.replace("DEV", "~kim")),
        );
        check("<ac:link ac:anchor=\"p 1\"><ac:link-body>x</ac:link-body></ac:link>", "[x](<#p 1>)");
        check(
            "<ac:link ac:anchor=\"p\"><ri:page ri:content-title=\"A\" /><ac:link-body>x</ac:link-body></ac:link>",
            "[x](https://wiki.example.com/c/display/DEV/A#p)",
        );
        check("<ac:link><ri:attachment ri:filename=\"a b.pdf\" /></ac:link>", "[a b.pdf](<attachment:a b.pdf>)");
        check("<ac:link><ri:user ri:userkey=\"2c92\" /></ac:link>", "@2c92");
        check("<ac:link><ri:user ri:username=\"kim\" /></ac:link>", "@kim");
        check(
            "<p><a href=\"https://x.y/a?b=1&amp;c=2\">z</a> <a href=\"https://x.y/\">https://x.y/</a></p>",
            "[z](https://x.y/a?b=1&c=2) https://x.y/",
        );
        check("<p><a href=\"https://x.y/a_(b)\">z</a> <a>w</a></p>", "[z](<https://x.y/a_(b)>) w");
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
        ];
        for (name, path) in paths {
            let got = convert_with(&attachment(name), &|name| Some(format!("img/{name}"))).expect("Markdown");
            let expected = match path.strip_prefix('<') {
                Some(path) => format!("![|9](<img/{path})"),
                None => format!("![|9](img/{path})"),
            };
            assert_eq!(got.text, expected);
        }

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
        check("<img src=\"https://x.y/a.png\" width=\"50%\" alt=\"A\"/>", "![A](https://x.y/a.png)");
        check(
            "<ac:image ac:title=\"Cap\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image>",
            "![Cap](https://x.y/a.png)",
        );
        check(
            "<ac:image><ri:attachment ri:filename=\"a.png\"><ri:page ri:content-title=\"B\" /></ri:attachment></ac:image>",
            "![](https://wiki.example.com/c/display/DEV/B#attachment:a.png)",
        );
        check("<img src=\"https://x.y/a.png\" alt=\"A\"/>", "![A](https://x.y/a.png)");
        check(
            "<a href=\"https://x.y/\"><ac:image><ri:attachment ri:filename=\"a.png\" /></ac:image></a>",
            "[![](attachment:a.png)](https://x.y/)",
        );
        check("<p><ac:emoticon ac:name=\"tick\" /> <time datetime=\"2026-12-25\" /></p>", ":tick: 2026-12-25");
    }

    #[test]
    fn tables() {
        check(
            "<table><colgroup><col/></colgroup><thead><tr><th>A</th><th><p>B</p></th></tr></thead><tbody><tr><td>a|b</td><td><p>c</p><p>d</p></td></tr><tr><td/></tr></tbody></table>",
            "| A | B |\n| --- | --- |\n| a\\|b | c<br>d |\n|  |  |",
        );
        check("<table><tbody><tr><th>A</th><td>1</td></tr></tbody></table>", "|  |  |\n| --- | --- |\n| **A** | 1 |");
        check(
            "<table><tbody><tr><td><ul><li>a</li><li>b</li></ul></td></tr></tbody></table>",
            "|  |\n| --- |\n| - a<br>- b |",
        );
        check("<table><tbody></tbody></table><p>x</p>", "x");
        check_lost(
            "<table><tbody><tr><th>A</th><th colspan=\"2\">B</th></tr><tr><td rowspan=\"2\">a</td><td>b</td><td>c</td></tr><tr><td>d</td><td>e</td></tr></tbody></table>",
            "| A | B |  |\n| --- | --- | --- |\n| a | b | c |\n|  | d | e |",
            &[("merged cell", 2)],
        );
    }

    /// Confluence stores such bodies although they are not valid HTML.
    #[test]
    fn text_in_odd_places_is_kept() {
        check(
            "<table><caption>Cap</caption>x<tbody>y<tr><td>a</td>z</tr></tbody></table>",
            "Cap\n\nx\n\ny\n\nz\n\n|  |\n| --- |\n| a |",
        );
        check("<ul>x<li>a</li><li>b<ul> c</ul></li>d<p>e</p></ul>", "x\n- a\n- b\n\n  c\n  d\n  e");
        check("<p>v <time>t</time></p>", "v t");
        check("<dl><dt>T</dt><dd>D</dd></dl><center>c</center>x", "T\n\nD\n\nc\n\nx");
    }

    #[test]
    fn what_has_no_markdown_is_counted() {
        check_lost(
            "<p><span style=\"color: red;\">a</span> <span style=\"background-color:#fff\">b</span> <span style=\"font-size:9px\">c</span> <font color=\"red\">d</font></p>",
            "a b c d",
            &[("colour", 3)],
        );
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
    fn a_body_that_cannot_be_parsed_is_an_error() {
        for storage in ["<p>a", "<p>a</b>", "a &nosuch; b", "<p a=\"&nosuch;\">x</p>", &"<div>".repeat(100_000)] {
            assert!(convert(storage).is_err(), "{}", &storage[..storage.len().min(40)]);
        }
        let deep = format!("{}x{}", "<div>".repeat(100_000), "</div>".repeat(100_000));
        assert!(convert(&deep).is_err());
    }
}
