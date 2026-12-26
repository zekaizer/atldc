//! Reads Markdown into the model. No other file knows the parser.

use std::collections::HashSet;

use comrak::nodes::{ListType, Node, NodeCodeBlock, NodeLink, NodeList, NodeTable, NodeValue, TableAlignment};
use comrak::{Arena, Options, parse_document};

use crate::Lost;
use crate::model::{Align, Block, Cell, Inline, Style, Task};

const LEVELS: usize = 200;

/// Both servers keep links with these schemes. They drop others, or show an error in their place.
const SCHEMES: &[&str] = &["http", "https", "ftp", "mailto", "file"];

/// An error is a text that is nested too deep.
pub fn parse(markdown: &str) -> Result<(Vec<Block>, Lost), String> {
    let source = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let arena = Arena::new();
    let root = parse_document(&arena, &source, &options());
    if depth(root) > LEVELS {
        return Err(format!("the Markdown is nested deeper than {LEVELS} levels"));
    }
    let references = root.descendants().filter_map(|node| match &node.data().value {
        NodeValue::Link(link) | NodeValue::Image(link) => link.reference.clone(),
        _ => None,
    });
    let mut parser =
        Parser { lines: source.split('\n').collect(), references: references.collect(), lost: Lost::default() };
    let blocks = parser.blocks(root, false);
    Ok((blocks, parser.lost))
}

fn options() -> Options<'static> {
    let mut options = Options::default();
    let extension = &mut options.extension;
    extension.table = true;
    extension.tasklist = true;
    extension.strikethrough = true;
    // A single tilde then is a node of its own, which becomes text again: `10~20, 30~40` strikes nothing out.
    extension.subscript = true;
    extension.autolink = true;
    extension.cjk_friendly_emphasis = true;
    // Without this a line like `[INFO]: done` goes away and leaves no trace.
    options.parse.leave_link_reference_definitions = true;
    options
}

/// Does not recurse, so no text is too deep for it.
fn depth(root: Node<'_>) -> usize {
    use comrak::arena_tree::NodeEdge;
    let mut depth = 0;
    let mut deepest = 0;
    for edge in root.traverse() {
        match edge {
            NodeEdge::Start(_) => depth += 1,
            NodeEdge::End(_) => depth -= 1,
        }
        deepest = deepest.max(depth);
    }
    deepest
}

struct Parser<'s> {
    lines: Vec<&'s str>,
    /// The labels of link definitions that are in use.
    references: HashSet<String>,
    lost: Lost,
}

impl Parser<'_> {
    fn blocks(&mut self, parent: Node<'_>, tight: bool) -> Vec<Block> {
        let paragraph = |line| if tight { Block::Plain(line) } else { Block::Paragraph(line) };
        let mut blocks = Vec::new();
        for node in parent.children() {
            match &node.data().value {
                NodeValue::Paragraph => blocks.push(paragraph(self.inlines(node))),
                NodeValue::Heading(heading) => {
                    let line = self.inlines(node);
                    if !line.is_empty() {
                        blocks.push(Block::Heading(heading.level, line));
                    }
                }
                NodeValue::CodeBlock(code) => blocks.push(self.code(code)),
                NodeValue::HtmlBlock(html) => {
                    let mut line = Vec::new();
                    for text in html.literal.trim_end().split('\n') {
                        if !line.is_empty() {
                            line.push(Inline::Break);
                        }
                        line.push(self.text(text));
                    }
                    blocks.push(paragraph(line));
                }
                NodeValue::BlockQuote => blocks.push(Block::Quote(self.blocks(node, false))),
                NodeValue::List(list) => blocks.push(self.list(node, list)),
                NodeValue::Table(table) => blocks.push(self.table(node, table)),
                NodeValue::ThematicBreak(_) => blocks.push(Block::Rule),
                NodeValue::LinkReferenceDefinition(definition) => {
                    if !self.references.contains(&definition.normalized_label) {
                        self.lost.add("unused link definition");
                    }
                }
                other => {
                    self.lost.add(other.xml_node_name());
                    blocks.extend(self.blocks(node, tight));
                }
            }
        }
        blocks
    }

    fn code(&mut self, code: &NodeCodeBlock) -> Block {
        let info = code.info.trim();
        let (language, rest) = info.split_once(|c: char| c == ',' || c.is_whitespace()).unwrap_or((info, ""));
        if !rest.is_empty() {
            self.lost.add("code block option");
        }
        let text = code.literal.strip_suffix('\n').unwrap_or(&code.literal);
        Block::Code { language: (!language.is_empty()).then(|| self.clean(language)), text: self.clean(text) }
    }

    fn list(&mut self, node: Node<'_>, list: &NodeList) -> Block {
        let ordered = list.list_type == ListType::Ordered;
        if ordered && list.start != 1 {
            self.lost.add("list start number");
        }
        let mut done = Vec::new();
        let mut items = Vec::new();
        for item in node.children() {
            done.push(match &item.data().value {
                NodeValue::TaskItem(task) => Some(task.symbol.is_some()),
                _ => None,
            });
            items.push(self.blocks(item, list.tight));
        }
        if !ordered && done.iter().all(Option::is_some) {
            let task = |(body, done): (_, Option<bool>)| Task { done: done == Some(true), body };
            return Block::Tasks(items.into_iter().zip(done).map(task).collect());
        }
        for (body, done) in items.iter_mut().zip(done) {
            if let Some(done) = done {
                self.lost.add("checkbox");
                let sign = Inline::Text(if done { "☑ " } else { "☐ " }.to_owned());
                match body.first_mut() {
                    Some(Block::Paragraph(line) | Block::Plain(line)) => line.insert(0, sign),
                    _ => body.insert(0, Block::Plain(vec![sign])),
                }
            }
        }
        Block::List { ordered, items }
    }

    fn table(&mut self, node: Node<'_>, table: &NodeTable) -> Block {
        let columns = table.alignments.iter().map(|alignment| match alignment {
            TableAlignment::None => None,
            TableAlignment::Left => Some(Align::Left),
            TableAlignment::Center => Some(Align::Center),
            TableAlignment::Right => Some(Align::Right),
        });
        let columns: Vec<_> = columns.collect();
        let mut rows = node.children().map(|row| {
            for _ in columns.len()..self.cells(row) {
                self.lost.add("table cell");
            }
            row.children().map(|cell| self.inlines(cell)).collect::<Vec<Cell>>()
        });
        let header = rows.next().filter(|header| header.iter().any(|cell| !cell.is_empty()));
        let rows = rows.collect();
        Block::Table { columns, header, rows }
    }

    /// How many cells the text has for a row. The parser drops those that have no column.
    fn cells(&self, row: Node<'_>) -> usize {
        let place = row.data().sourcepos;
        let line = self.lines.get(place.start.line - 1).map_or("", |line| line.trim_end()).as_bytes();
        let line = line.get(place.start.column - 1..).unwrap_or_default();
        let ends = |i: usize| line[i] == b'|' && (i == 0 || line[i - 1] != b'\\');
        let pipes = (1..line.len()).filter(|i| ends(*i)).count();
        if line.len() > 1 && ends(line.len() - 1) { pipes } else { pipes + 1 }
    }

    fn inlines(&mut self, parent: Node<'_>) -> Vec<Inline> {
        let mut line = Vec::new();
        for node in parent.children() {
            match &node.data().value {
                NodeValue::Text(text) => line.push(self.text(text)),
                NodeValue::Code(code) => line.push(Inline::Code(self.clean(&code.literal))),
                NodeValue::SoftBreak | NodeValue::LineBreak => line.push(Inline::Break),
                NodeValue::HtmlInline(html) if is_break(html) => line.push(Inline::Break),
                NodeValue::HtmlInline(html) => line.push(self.text(html)),
                NodeValue::Strong(_) => line.push(Inline::Styled(Style::Strong, self.inlines(node))),
                NodeValue::Emph(_) => line.push(Inline::Styled(Style::Emphasis, self.inlines(node))),
                NodeValue::Strikethrough(_) => line.push(Inline::Styled(Style::Deleted, self.inlines(node))),
                NodeValue::Subscript => {
                    line.push(Inline::Text("~".to_owned()));
                    line.extend(self.inlines(node));
                    line.push(Inline::Text("~".to_owned()));
                }
                NodeValue::Link(link) => self.link(node, link, &mut line),
                other => {
                    self.lost.add(other.xml_node_name());
                    line.extend(self.inlines(node));
                }
            }
        }
        line
    }

    fn link(&mut self, node: Node<'_>, link: &NodeLink, line: &mut Vec<Inline>) {
        let url = self.clean(&link.url).replace(char::is_whitespace, "%20");
        let content = self.inlines(node);
        let problem = match url.split_once(':') {
            Some((scheme, _)) if SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) => None,
            Some((scheme, _)) if is_scheme(scheme) => Some(format!("link {}:", scheme.to_ascii_lowercase())),
            _ if url.starts_with('#') => Some("link to a heading".to_owned()),
            _ => Some("relative link".to_owned()),
        };
        let Some(problem) = problem else {
            if !link.title.is_empty() {
                self.lost.add("link title");
            }
            let content = if content.is_empty() { vec![Inline::Text(url.clone())] } else { content };
            return line.push(Inline::Link { url, content });
        };
        // `<std::string>` is a link by the rules of Markdown.
        if in_angle_brackets(node, link) {
            line.push(Inline::Text("<".to_owned()));
            line.extend(content);
            return line.push(Inline::Text(">".to_owned()));
        }
        self.lost.add(&problem);
        line.extend(content);
    }

    fn text(&mut self, text: &str) -> Inline {
        Inline::Text(self.clean(text).replace('\n', " "))
    }

    /// Leaves out what XML cannot have. An entity like `&#8;` can bring it in.
    fn clean(&mut self, text: &str) -> String {
        let bad = |c: char| {
            (c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\u{7f}')) || matches!(c, '\u{fffe}' | '\u{ffff}')
        };
        for _ in text.chars().filter(|c| bad(*c)) {
            self.lost.add("control character");
        }
        text.replace(bad, "")
    }
}

fn is_break(html: &str) -> bool {
    let name = html.trim_start_matches('<').trim_end_matches('>').trim_end_matches('/').trim_end();
    name.eq_ignore_ascii_case("br")
}

/// A single letter is the drive of a Windows path.
fn is_scheme(name: &str) -> bool {
    name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

fn in_angle_brackets(node: Node<'_>, link: &NodeLink) -> bool {
    let (place, text) = (node.data().sourcepos, node.first_child().map(|text| text.data().sourcepos));
    link.reference.is_none()
        && text.is_some_and(|text| place.end.line == text.end.line && place.end.column == text.end.column + 1)
}
