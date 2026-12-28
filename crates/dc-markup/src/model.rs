//! What a Markdown text says, as both text formats can write it.

use serde::Deserialize;

#[derive(Debug)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// The text of an item in a list without blank lines: it is no paragraph of its own.
    Plain(Vec<Inline>),
    Heading(u8, Vec<Inline>),
    Code {
        language: Option<String>,
        text: String,
    },
    Quote(Vec<Block>),
    Callout {
        kind: Kind,
        title: Vec<Inline>,
        body: Vec<Block>,
    },
    List {
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Tasks(Vec<Task>),
    Table {
        columns: Vec<Option<Align>>,
        header: Option<Vec<Cell>>,
        rows: Vec<Vec<Cell>>,
    },
    Rule,
    /// The notes that `Inline::Footnote` refers to, from number 1. Only the last block of a text can be this.
    Footnotes(Vec<Vec<Block>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
    Panel,
    Expand,
}

/// The name of each callout in Markdown, and the macro of Confluence that has the colour of the callout on GitHub. No
/// macro is purple, so `important` is blue. Of two callouts with one macro, the first comes back. In the order of `Kind`.
const CALLOUTS: &[(Kind, &str, &str)] = &[
    (Kind::Note, "note", "info"),
    (Kind::Tip, "tip", "tip"),
    (Kind::Important, "important", "info"),
    (Kind::Warning, "warning", "note"),
    (Kind::Caution, "caution", "warning"),
    (Kind::Panel, "panel", "panel"),
    (Kind::Expand, "expand", "expand"),
];

impl Kind {
    pub fn of_name(name: &str) -> Option<Self> {
        CALLOUTS.iter().find(|(_, known, _)| *known == name).map(|(kind, ..)| *kind)
    }

    pub fn of_macro(name: &str) -> Option<Self> {
        CALLOUTS.iter().find(|(.., known)| *known == name).map(|(kind, ..)| *kind)
    }

    pub fn name(self) -> &'static str {
        CALLOUTS[self as usize].1
    }

    pub fn macro_name(self) -> &'static str {
        CALLOUTS[self as usize].2
    }
}

#[derive(Debug)]
pub struct Task {
    pub done: bool,
    pub body: Vec<Block>,
}

pub type Cell = Vec<Inline>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug)]
pub enum Inline {
    Text(String),
    Code(String),
    Break,
    Styled(Style, Vec<Inline>),
    Link {
        to: Target,
        /// Empty if there is none.
        title: String,
        content: Vec<Inline>,
    },
    Image {
        from: Source,
        alt: String,
        /// Empty if there is none.
        title: String,
        /// In pixels.
        width: Option<u32>,
    },
    /// A place that a link of the same text can go to.
    Anchor(String),
    /// Of the user with this name, if `is_user` says yes to it. Any other name was meant as one. It is never in a link.
    Mention(String),
    Footnote {
        number: usize,
        /// Of several references to one note, the first.
        first: bool,
    },
}

#[derive(Debug)]
pub enum Target {
    /// Absolute, with one of the schemes that both servers keep, and without white space.
    Url(String),
    /// A heading of the same text: what it says, and how many earlier headings say the same.
    Heading { text: String, earlier: usize },
    /// The name of an `Inline::Anchor`.
    Anchor(String),
    /// The file name of an attachment.
    Attachment(String),
}

#[derive(Debug)]
pub enum Source {
    /// As `Target::Url`.
    Url(String),
    /// The file name of an attachment.
    Attachment(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Strong,
    Emphasis,
    Deleted,
    Underlined,
    Subscript,
    Superscript,
    Small,
    Marked,
}

/// Starts the name of a mention that has the key of the user in place of the name, as Confluence stores it.
pub const USER_KEY: &str = "userkey:";

/// Whether `[~name]` can be a mention. One with another name is text, as Markdown or Jira would not take it for one.
pub fn is_user(name: &str) -> bool {
    let is_sign = |c: char| c.is_control() || "[]{}|^#\\<>&\"`*!~".contains(c);
    !matches!(name, "" | USER_KEY) && name.trim() == name && !name.contains(is_sign)
}

/// A length of HTML in pixels. `None` is one in other units, or one that is not above zero.
pub fn length(length: &str) -> Option<f64> {
    let number = length.trim();
    let length = number.strip_suffix("px").unwrap_or(number).parse().ok()?;
    (length > 0.0 && length <= f64::from(i32::MAX)).then_some(length)
}

/// `length` in whole pixels.
pub fn pixels(text: &str) -> Option<u32> {
    length(text).map(|length| length.ceil() as u32)
}

/// Every line of the text in its order, with whether it is a heading.
pub fn lines<'b>(blocks: &'b [Block], found: &mut Vec<(bool, &'b [Inline])>) {
    for block in blocks {
        match block {
            Block::Paragraph(line) | Block::Plain(line) => found.push((false, line)),
            Block::Heading(_, line) => found.push((true, line)),
            Block::Quote(blocks) => lines(blocks, found),
            Block::Callout { title, body, .. } => {
                found.push((false, title));
                lines(body, found);
            }
            Block::List { items, .. } | Block::Footnotes(items) => items.iter().for_each(|item| lines(item, found)),
            Block::Tasks(tasks) => tasks.iter().for_each(|task| lines(&task.body, found)),
            Block::Table { header, rows, .. } => {
                found.extend(header.iter().chain(rows).flatten().map(|cell| (false, cell.as_slice())));
            }
            Block::Code { .. } | Block::Rule => {}
        }
    }
}

/// What a line says without its marks. A line break is a space, and an image is its `alt` text.
pub fn plain(line: &[Inline]) -> String {
    let text = line.iter().map(|inline| match inline {
        Inline::Text(text) | Inline::Code(text) => text.clone(),
        Inline::Break => " ".to_owned(),
        Inline::Styled(_, line) | Inline::Link { content: line, .. } => plain(line),
        Inline::Image { alt, .. } => alt.clone(),
        Inline::Mention(name) => format!("[~{name}]"),
        Inline::Anchor(_) | Inline::Footnote { .. } => String::new(),
    });
    text.collect()
}

/// How many mentions a line has.
pub fn mentions(line: &[Inline]) -> usize {
    let count = |inline: &Inline| match inline {
        Inline::Styled(_, line) | Inline::Link { content: line, .. } => mentions(line),
        inline => usize::from(matches!(inline, Inline::Mention(_))),
    };
    line.iter().map(count).sum()
}

/// How many tasks are in the blocks.
pub fn tasks(blocks: &[Block]) -> usize {
    let inside = |block: &Block| match block {
        Block::Tasks(items) => items.iter().map(|task| 1 + tasks(&task.body)).sum(),
        Block::List { items, .. } | Block::Footnotes(items) => items.iter().map(|item| tasks(item)).sum(),
        Block::Quote(body) | Block::Callout { body, .. } => tasks(body),
        _ => 0,
    };
    blocks.iter().map(inside).sum()
}
