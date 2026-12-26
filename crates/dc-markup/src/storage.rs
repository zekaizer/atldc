//! Writes the storage format of Confluence.

use crate::Converted;
use crate::model::{Align, Block, Cell, Inline, Style};
use crate::parse::parse;

/// The body of a Confluence page or comment in storage format. An error is Markdown that is nested too deep.
///
/// The result is well-formed whatever the text, and no text becomes a macro.
pub fn markdown_to_storage(markdown: &str) -> Result<Converted, String> {
    let (blocks, lost) = parse(markdown)?;
    let mut writer = Writer { text: String::new(), tasks: 0 };
    writer.blocks(&blocks);
    Ok(Converted { text: writer.text, lost })
}

struct Writer {
    text: String,
    /// The number of the last task: a page cannot have two tasks of one number.
    tasks: usize,
}

impl Writer {
    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            self.block(block);
        }
    }

    fn block(&mut self, block: &Block) {
        match block {
            Block::Paragraph(line) => self.element("p", |w| w.line(line)),
            Block::Plain(line) => self.line(line),
            Block::Heading(level, line) => self.element(&format!("h{level}"), |w| w.line(line)),
            Block::Code { language, text } => self.element("ac:structured-macro ac:name=\"code\"", |w| {
                // Without a language the server colours the text as Java.
                w.element("ac:parameter ac:name=\"language\"", |w| w.escaped(language.as_deref().unwrap_or("text")));
                w.element("ac:plain-text-body", |w| {
                    w.text += &format!("<![CDATA[{}]]>", text.replace("]]>", "]]]]><![CDATA[>"));
                });
            }),
            Block::Quote(blocks) => self.element("blockquote", |w| w.blocks(blocks)),
            Block::List { ordered, items } => self.element(if *ordered { "ol" } else { "ul" }, |w| {
                for item in items {
                    w.element("li", |w| w.blocks(item));
                }
            }),
            Block::Tasks(tasks) => self.element("ac:task-list", |w| {
                for task in tasks {
                    w.tasks += 1;
                    let id = w.tasks.to_string();
                    w.element("ac:task", |w| {
                        w.element("ac:task-id", |w| w.text += &id);
                        w.element("ac:task-status", |w| w.text += if task.done { "complete" } else { "incomplete" });
                        w.element("ac:task-body", |w| w.blocks(&task.body));
                    });
                }
            }),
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
        }
    }

    fn row(&mut self, tag: &str, columns: &[Option<Align>], row: &[Cell]) {
        self.element("tr", |w| {
            for (align, cell) in columns.iter().zip(row) {
                let tag = match align {
                    None => tag.to_owned(),
                    Some(Align::Left) => format!("{tag} style=\"text-align: left;\""),
                    Some(Align::Center) => format!("{tag} style=\"text-align: center;\""),
                    Some(Align::Right) => format!("{tag} style=\"text-align: right;\""),
                };
                w.element(&tag, |w| w.line(cell));
            }
        });
    }

    fn line(&mut self, line: &[Inline]) {
        for inline in line {
            match inline {
                Inline::Text(text) => self.escaped(text),
                Inline::Code(text) => self.element("code", |w| w.escaped(text)),
                Inline::Break => self.text += "<br />",
                Inline::Styled(style, line) => {
                    let tag = match style {
                        Style::Strong => "strong",
                        Style::Emphasis => "em",
                        Style::Deleted => "del",
                    };
                    self.element(tag, |w| w.line(line));
                }
                Inline::Link { url, content } => {
                    self.element(&format!("a href=\"{}\"", escape(url)), |w| w.line(content));
                }
            }
        }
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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
