//! What a Markdown text says, as both text formats can write it.

use std::fmt;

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

impl Kind {
    /// Of two callouts with one macro, the first comes back.
    const ALL: [Kind; 7] =
        [Kind::Note, Kind::Tip, Kind::Important, Kind::Warning, Kind::Caution, Kind::Panel, Kind::Expand];

    /// The name of the callout in Markdown, and the macro of Confluence that has the colour of the callout on GitHub. No
    /// macro is purple, so `important` is blue.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Kind::Note => ("note", "info"),
            Kind::Tip => ("tip", "tip"),
            Kind::Important => ("important", "info"),
            Kind::Warning => ("warning", "note"),
            Kind::Caution => ("caution", "warning"),
            Kind::Panel => ("panel", "panel"),
            Kind::Expand => ("expand", "expand"),
        }
    }

    pub fn of_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn of_macro(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.macro_name() == name)
    }

    pub fn name(self) -> &'static str {
        self.names().0
    }

    pub fn macro_name(self) -> &'static str {
        self.names().1
    }
}

#[derive(Debug)]
pub struct Task {
    pub done: bool,
    pub body: Vec<Block>,
}

impl Task {
    /// What begins the text of a task where the format has no tasks.
    pub fn sign(done: bool) -> &'static str {
        if done { "☑ " } else { "☐ " }
    }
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
    /// Never in a link.
    Macro(Macro),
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

impl Style {
    /// That of an element of HTML, which the storage format has too.
    pub fn of_tag(name: &str) -> Option<Self> {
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
}

/// A macro of Confluence without a body, as `[macro NAME: KEY=VALUE, KEY=VALUE]` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Macro {
    pub name: String,
    /// The key and the value of each. No two have the same key.
    pub parameters: Vec<(String, String)>,
}

impl Macro {
    /// `label` is what the notation has between its brackets. A comma that no `KEY=` follows belongs to the value, and so
    /// does a backslash.
    ///
    /// `None` is one that has something without a key, or a value with a mark that Markdown reads first or with a backslash
    /// at its end, which looks like that of the bracket behind it.
    pub fn read(label: &str) -> Option<Self> {
        let rest = label.strip_prefix("macro ")?;
        let (name, rest) = rest.split_once(':').map_or((rest, None), |(name, rest)| (name, Some(rest)));
        let is_tag = |after: &str| after.starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c));
        if !is_name(name)
            || label.contains(|c: char| c == '`' || c.is_control())
            || label.ends_with('\\')
            || label.split('<').skip(1).any(is_tag)
        {
            return None;
        }
        let mut parameters: Vec<(String, String)> = Vec::new();
        for part in rest.iter().flat_map(|rest| rest.split(',')) {
            match part.split_once('=').filter(|(key, _)| is_name(key.trim())) {
                Some((key, _)) if parameters.iter().any(|(known, _)| known == key.trim()) => return None,
                Some((key, value)) => parameters.push((key.trim().to_owned(), value.trim_start().to_owned())),
                None => {
                    let (_, value) = parameters.last_mut()?;
                    value.extend([",", part]);
                }
            }
        }
        Some(Macro { name: name.to_owned(), parameters })
    }
}

/// Whether a macro or a parameter in the notation can have this name.
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c))
}

/// The notation.
impl fmt::Display for Macro {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[macro {}", self.name)?;
        for (i, (key, value)) in self.parameters.iter().enumerate() {
            write!(f, "{} {key}={value}", if i == 0 { ":" } else { "," })?;
        }
        f.write_str("]")
    }
}

/// Splits `text` at each `{#name}` that is an anchor: the text before each with its name, and what is behind the last.
pub fn at_anchors(text: &str, is_anchor: impl Fn(&str) -> bool) -> (Vec<(&str, &str)>, &str) {
    let (mut found, mut start) = (Vec::new(), 0);
    for (at, sign) in text.match_indices("{#") {
        let name = text[at + sign.len()..].split_once('}').map(|(name, _)| name);
        if let Some(name) = name.filter(|name| !name.contains(sign) && is_anchor(name)) {
            found.push((&text[start..at], name));
            start = at + sign.len() + name.len() + "}".len();
        }
    }
    (found, &text[start..])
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
        Inline::Macro(shown) => shown.to_string(),
        Inline::Anchor(_) | Inline::Footnote { .. } => String::new(),
    });
    text.collect()
}

/// The mentions and the macros of a line.
pub fn labels(line: &[Inline]) -> Vec<&Inline> {
    let mut found = Vec::new();
    for inline in line {
        match inline {
            Inline::Styled(_, line) | Inline::Link { content: line, .. } => found.extend(labels(line)),
            Inline::Mention(_) | Inline::Macro(_) => found.push(inline),
            _ => {}
        }
    }
    found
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
