//! What a Markdown text says, as both text formats can write it.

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
}

#[derive(Debug)]
pub struct Task {
    pub done: bool,
    pub body: Vec<Block>,
}

pub type Cell = Vec<Inline>;

#[derive(Debug, Clone, Copy)]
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
    /// The URL is absolute and has no white space.
    Link {
        url: String,
        content: Vec<Inline>,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum Style {
    Strong,
    Emphasis,
    Deleted,
}
