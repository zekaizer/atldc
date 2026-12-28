//! Writes the storage format of Confluence.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::take;
use std::rc::Rc;
use std::slice::from_ref;

use crate::model::{Align, Block, Cell, Inline, Kind, Source, Style, Target, Task, USER_KEY, is_user, plain};
use crate::parse::{in_anchor, parse};
use crate::read::without_anchors;
use crate::theme::Css;
use crate::words::line_key;
use crate::{Body, CodeBlock, Draw, Image, Lost, Macros, NewMacro, Theme};

/// The body of a Confluence page or comment in storage format. An error is Markdown that is nested too deep.
///
/// The result is well-formed whatever the text. `[macro NAME: KEY=VALUE]` is a macro without a body.
///
/// `file` gives the content of an image file that the Markdown shows by a relative path, if there is such a file.
/// A code block that `draw` draws is an image that has the code block in it, as `docs/svg-source.md` says. One of a
/// language in `macros` is that macro, and not drawn.
///
/// `theme` is only about the look, such as the width of an image that has none in the Markdown, but one without a look for `<mark>` loses that.
pub fn markdown_to_storage(
    markdown: &str,
    file: &dyn Fn(&str) -> Option<Vec<u8>>,
    draw: Draw<'_>,
    macros: &Macros,
    theme: &Theme,
) -> Result<Body, String> {
    let draw = |block: &CodeBlock| if macros.contains_key(block.language()) { None } else { draw(block) };
    let (blocks, lost, images) = parse(markdown, file, &draw, theme.images)?;
    let mut writer = Writer::new(macros, theme, 0);
    writer.lost = lost;
    writer.blocks(&blocks);
    Ok(writer.body(images))
}

#[derive(Clone)]
pub struct Writer<'a> {
    pub text: String,
    macros: &'a Macros,
    theme: &'a Theme,
    /// The names of those of `macros` that `text` has.
    pub shown: BTreeSet<String>,
    /// As in `Body`.
    pub users: BTreeSet<String>,
    /// As in `Body`.
    pub new_macros: Vec<NewMacro>,
    /// The number of the last task: a page cannot have two tasks of one number.
    tasks: usize,
    /// The names that `text` has.
    pub attachments: HashSet<String>,
    /// The footnotes that so far only a title of `expand` refers to, which has no links.
    unplaced: HashSet<usize>,
    /// The links that the page had before, by their `line_key`. A link that says the same is written like that.
    pub links: Rc<HashMap<String, &'a str>>,
    /// The anchors that the page had before. A text such as `{#name}` stands for them.
    pub anchors: HashSet<String>,
    /// The names of the macros that the page had with a body before. The notation has no body, so it is text for these.
    pub with_body: HashSet<String>,
    pub lost: Lost,
}

impl<'a> Writer<'a> {
    /// `tasks` is the highest number that a task of the page has already.
    pub fn new(macros: &'a Macros, theme: &'a Theme, tasks: usize) -> Self {
        Writer {
            text: String::new(),
            macros,
            theme,
            shown: BTreeSet::new(),
            users: BTreeSet::new(),
            new_macros: Vec::new(),
            tasks,
            attachments: HashSet::new(),
            unplaced: HashSet::new(),
            links: Rc::default(),
            anchors: HashSet::new(),
            with_body: HashSet::new(),
            lost: Lost::default(),
        }
    }

    /// `images` can have more than the text shows.
    pub fn body(self, mut images: Vec<Image>) -> Body {
        // The title of `expand` has only the text of an image.
        images.retain(|image| self.attachments.contains(&image.name));
        let Writer { text, lost, shown: macros, new_macros, users, .. } = self;
        Body { text, lost, images, macros, new_macros, users }
    }

    pub fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            self.block(block);
        }
    }

    pub fn block(&mut self, block: &Block) {
        match block {
            Block::Paragraph(line) => self.element("p", |w| w.line(line)),
            Block::Plain(line) => self.line(line),
            Block::Heading(level, line) => self.element(&format!("h{level}"), |w| w.line(line)),
            Block::Code { language, text } => {
                let name = language.as_ref().and_then(|language| self.macros.get(language));
                self.shown.extend(name.cloned());
                let tag = format!("ac:structured-macro ac:name=\"{}\"", escape(name.map_or("code", String::as_str)));
                self.element(&tag, |w| {
                    if name.is_none() {
                        // Without a language the server colours the text as Java.
                        let language = language.as_deref().unwrap_or("text");
                        w.element("ac:parameter ac:name=\"language\"", |w| w.escaped(language));
                    }
                    w.element("ac:plain-text-body", |w| w.code(text));
                })
            }
            Block::Quote(blocks) => self.element("blockquote", |w| w.blocks(blocks)),
            Block::List { ordered, items } => self.element(if *ordered { "ol" } else { "ul" }, |w| {
                items.iter().for_each(|item| w.item(item));
            }),
            Block::Tasks(tasks) => self.element("ac:task-list", |w| tasks.iter().for_each(|task| w.task(task))),
            Block::Table { columns, header, rows } => self.element("table", |w| {
                if let Some(header) = header {
                    w.element("thead", |w| w.row("th", columns, header));
                }
                w.element("tbody", |w| {
                    for row in rows {
                        w.row("td", columns, row);
                    }
                });
            }),
            Block::Rule => self.text += "<hr />",
            Block::Callout { kind, title, body } => self.callout(*kind, title, body),
            Block::Footnotes(notes) => {
                self.text += "<hr />";
                // Any note can be the first to refer to another, also to one before it.
                let before = take(&mut self.text);
                let mut texts = Vec::new();
                for note in notes {
                    self.blocks(note);
                    texts.push(take(&mut self.text));
                }
                self.text = before;
                self.element("ol", |w| {
                    for (text, number) in texts.iter().zip(1..) {
                        w.element("li", |w| w.note(text, number));
                    }
                });
            }
        }
    }

    pub fn item(&mut self, item: &[Block]) {
        self.element("li", |w| {
            let start = w.text.len();
            w.blocks(item);
            // The server removes an empty item, and the numbers after it would change.
            if w.text.len() == start {
                w.text += "<br />";
            }
        });
    }

    pub fn task(&mut self, task: &Task) {
        self.tasks += 1;
        let id = self.tasks.to_string();
        self.element("ac:task", |w| {
            w.element("ac:task-id", |w| w.text += &id);
            w.element("ac:task-status", |w| w.text += status(task.done));
            w.element("ac:task-body", |w| w.blocks(&task.body));
        });
    }

    /// The content of a macro with code.
    pub fn code(&mut self, text: &str) {
        self.text += &format!("<![CDATA[{}]]>", text.replace("]]>", "]]]]><![CDATA[>"));
    }

    fn callout(&mut self, kind: Kind, title: &[Inline], body: &[Block]) {
        let text = plain(title);
        let formatted = title.iter().any(|inline| !matches!(inline, Inline::Text(_)));
        // `expand` hides its body, so a title there would not show.
        let in_body = formatted && kind != Kind::Expand;
        if formatted && !in_body {
            self.lost.add_labels(title);
            if !title.iter().all(|inline| matches!(inline, Inline::Text(_) | Inline::Mention(_) | Inline::Macro(_))) {
                self.lost.add("title formatting");
            }
            add_notes(title, &mut self.unplaced);
        }
        self.element(&format!("ac:structured-macro ac:name=\"{}\"", kind.macro_name()), |w| {
            if !in_body && !text.trim().is_empty() {
                w.element("ac:parameter ac:name=\"title\"", |w| w.escaped(text.trim()));
            }
            if !in_body && body.is_empty() {
                w.text += "<ac:rich-text-body />";
                return;
            }
            w.element("ac:rich-text-body", |w| {
                if in_body {
                    w.element("p", |w| w.element("strong", |w| w.line(title)));
                }
                w.blocks(body);
            });
        });
    }

    /// The way back is at the end of the text. There is none if no link goes to the note.
    fn note(&mut self, text: &str, number: usize) {
        if self.unplaced.contains(&number) {
            self.text += text;
            return;
        }
        let text = if text.is_empty() { "<p></p>" } else { text };
        self.text += "<p>";
        self.anchor(&format!("fn-{number}"));
        let text = text.strip_prefix("<p>").unwrap_or_else(|| {
            self.text += "</p>";
            text
        });
        match text.strip_suffix("</p>") {
            Some("") => {}
            Some(text) => self.text.extend([text, " "]),
            None => self.text.extend([text, "<p>"]),
        }
        self.link_to(&format!("fnref-{number}"), |w| w.text += "↩");
        self.text += "</p>";
    }

    pub fn row(&mut self, tag: &str, columns: &[Option<Align>], row: &[Cell]) {
        self.element("tr", |w| columns.iter().zip(row).for_each(|(align, cell)| w.cell(tag, *align, cell)));
    }

    pub fn cell(&mut self, tag: &str, align: Option<Align>, cell: &[Inline]) {
        let tag = match align {
            None => tag.to_owned(),
            Some(Align::Left) => format!("{tag} style=\"text-align: left;\""),
            Some(Align::Center) => format!("{tag} style=\"text-align: center;\""),
            Some(Align::Right) => format!("{tag} style=\"text-align: right;\""),
        };
        self.element(&tag, |w| w.line(cell));
    }

    pub fn line(&mut self, line: &[Inline]) {
        for inline in line {
            if matches!(inline, Inline::Link { .. })
                && !self.links.is_empty()
                && let Some(link) = self.links.get(&line_key(from_ref(inline)))
            {
                self.text += link;
                continue;
            }
            match inline {
                Inline::Text(text) => {
                    let mut parts = text.split("{#");
                    self.escaped(parts.next().unwrap_or_default());
                    for part in parts {
                        match part.split_once('}').filter(|(name, _)| self.anchors.contains(*name)) {
                            Some((name, rest)) => {
                                self.anchor(name);
                                self.escaped(rest);
                            }
                            None => {
                                self.text += "{#";
                                self.escaped(part);
                            }
                        }
                    }
                }
                Inline::Code(text) => {
                    self.element(&with_style("code", &self.theme.confluence.code), |w| w.escaped(text));
                }
                Inline::Break => self.text += "<br />",
                Inline::Styled(Style::Marked, line) if self.theme.confluence.mark.text().is_empty() => {
                    self.lost.add("<mark>");
                    self.line(line);
                }
                Inline::Styled(style, line) => {
                    let tag = match style {
                        Style::Strong => "strong",
                        Style::Emphasis => "em",
                        Style::Deleted => "del",
                        Style::Underlined => "u",
                        Style::Subscript => "sub",
                        Style::Superscript => "sup",
                        Style::Small => "small",
                        Style::Marked => &with_style("span", &self.theme.confluence.mark),
                    };
                    self.element(tag, |w| w.line(line));
                }
                Inline::Link { to, title, content } => {
                    if !title.is_empty() {
                        self.lost.add("link title");
                    }
                    match to {
                        Target::Url(url) => {
                            self.element(&format!("a href=\"{}\"", escape(url)), |w| w.line(content));
                        }
                        Target::Anchor(name) => self.link_to(name, |w| w.line(content)),
                        Target::Heading { text, earlier } => {
                            let mut name = without_anchors(&in_anchor(text), |name| self.anchors.contains(name));
                            if *earlier > 0 {
                                name += &format!(".{earlier}");
                            }
                            self.link_to(&name, |w| w.line(content));
                        }
                        Target::Attachment(name) => self.element("ac:link", |w| {
                            w.attachment(name);
                            w.element("ac:link-body", |w| w.line(content));
                        }),
                    }
                }
                Inline::Image { from, alt, title, width } => {
                    let mut tag = "ac:image".to_owned();
                    for (name, value) in [("alt", alt), ("title", title)] {
                        if !value.is_empty() {
                            tag += &format!(" ac:{name}=\"{}\"", escape(value));
                        }
                    }
                    if let Some(width) = width {
                        tag += &format!(" ac:width=\"{width}\"");
                    }
                    self.element(&tag, |w| match from {
                        Source::Url(url) => w.text += &format!("<ri:url ri:value=\"{}\" />", escape(url)),
                        Source::Attachment(name) => w.attachment(name),
                    });
                }
                Inline::Anchor(name) => self.anchor(name),
                Inline::Mention(name) if !is_user(name) => {
                    self.users.insert(name.clone());
                    self.lost.add(&format!("mention {name}"));
                    self.escaped(&format!("[~{name}]"));
                }
                Inline::Mention(name) => {
                    self.users.insert(name.clone());
                    let (attribute, value) =
                        name.strip_prefix(USER_KEY).map_or(("username", name.as_str()), |key| ("userkey", key));
                    self.text += &format!("<ac:link><ri:user ri:{attribute}=\"{}\" /></ac:link>", escape(value));
                }
                Inline::Macro(shown) if self.with_body.contains(&shown.name) => {
                    self.new_macros.push(NewMacro { shown: shown.clone(), before: None });
                    self.lost.add(&format!("macro {}", shown.name));
                    self.escaped(&shown.to_string());
                }
                Inline::Macro(shown) => {
                    self.new_macros.push(NewMacro { shown: shown.clone(), before: None });
                    let mut tag = format!("ac:structured-macro ac:name=\"{}\"", escape(&shown.name));
                    // Without it Confluence looks for the parameters of the first version, and shows an error.
                    if shown.name == "contentbylabel" {
                        tag += " ac:schema-version=\"3\"";
                    }
                    if shown.parameters.is_empty() {
                        self.text += &format!("<{tag} />");
                    } else {
                        self.element(&tag, |w| {
                            shown.parameters.iter().for_each(|(key, value)| w.parameter(key, value))
                        });
                    }
                }
                Inline::Footnote { number, first } => {
                    if *first || self.unplaced.remove(number) {
                        self.anchor(&format!("fnref-{number}"));
                    }
                    self.link_to(&format!("fn-{number}"), |w| w.element("sup", |w| w.text += &format!("[{number}]")));
                }
            }
        }
    }

    /// Of a macro.
    pub fn parameter(&mut self, key: &str, value: &str) {
        self.element(&format!("ac:parameter ac:name=\"{}\"", escape(key)), |w| w.escaped(value));
    }

    /// `anchor` is the name of an anchor or the text of a heading.
    fn link_to(&mut self, anchor: &str, content: impl FnOnce(&mut Self)) {
        self.element(&format!("ac:link ac:anchor=\"{}\"", escape(anchor)), |w| w.element("ac:link-body", content));
    }

    fn anchor(&mut self, name: &str) {
        self.element("ac:structured-macro ac:name=\"anchor\"", |w| {
            w.element("ac:parameter ac:name=\"\"", |w| w.escaped(name));
        });
    }

    fn attachment(&mut self, name: &str) {
        self.attachments.insert(name.to_owned());
        self.text += &format!("<ri:attachment ri:filename=\"{}\" />", escape(name));
    }

    /// `tag` is the name of the element and its attributes.
    fn element(&mut self, tag: &str, content: impl FnOnce(&mut Self)) {
        self.text += &format!("<{tag}>");
        content(self);
        self.text += &format!("</{}>", tag.split(' ').next().unwrap_or(tag));
    }

    fn escaped(&mut self, text: &str) {
        self.text += &escape(text);
    }
}

/// What Confluence calls the state of a task.
pub fn status(is_done: bool) -> &'static str {
    if is_done { "complete" } else { "incomplete" }
}

/// The start of an element, for `Writer::element`.
fn with_style(name: &str, style: &Css) -> String {
    let style = style.text();
    if style.is_empty() { name.to_owned() } else { format!("{name} style=\"{}\"", escape(&style)) }
}

/// Adds the footnotes that a line is the first to refer to.
fn add_notes(line: &[Inline], notes: &mut HashSet<usize>) {
    for inline in line {
        match inline {
            Inline::Footnote { number, first: true } => {
                notes.insert(*number);
            }
            Inline::Styled(_, line) | Inline::Link { content: line, .. } => add_notes(line, notes),
            _ => {}
        }
    }
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
