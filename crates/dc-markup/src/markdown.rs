//! Writes a line of Markdown.

use crate::model::Style;

/// A piece of a line. White space is text.
#[derive(Debug, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    Code(String),
    Break,
    Start(Style),
    End(Style),
    /// What a link shows is between this and `LinkEnd`, which has the target.
    LinkStart,
    LinkEnd(String),
    /// A link that shows its target.
    Url(String),
    Image {
        alt: String,
        /// Empty if there is none.
        title: String,
        width: Option<u32>,
        target: String,
    },
    /// A reference to the footnote of this number.
    Note(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Place {
    /// The start of a block that can have more lines.
    Paragraph,
    /// After the marks of a heading.
    Heading,
    Cell,
}

/// The pieces start and end with neither white space nor a break.
pub(crate) fn line(pieces: &[Piece], place: Place) -> String {
    let mut out = String::new();
    let mut in_link = false;
    for (i, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Text(text) => out += text,
            Piece::Code(text) => out += &code(text),
            Piece::Break => {
                // A line without text would end the paragraph.
                let is_break = |i: Option<usize>| i.and_then(|i| pieces.get(i)) == Some(&Piece::Break);
                let is_one = !is_break(i.checked_sub(1)) && !is_break(Some(i + 1));
                out += if place == Place::Paragraph && !in_link && is_one { "\n" } else { "<br>" };
            }
            Piece::Start(style) => out += marks(*style).0,
            Piece::End(style) => out += marks(*style).1,
            Piece::LinkStart => {
                in_link = true;
                out.push('[');
            }
            Piece::LinkEnd(target) => {
                in_link = false;
                out += &format!("]({})", destination(target));
            }
            Piece::Url(url) => {
                let is_apart = |i: Option<&Piece>, at_end: bool| match i {
                    None | Some(Piece::Break) => true,
                    Some(Piece::Text(text)) if at_end => text.ends_with(' '),
                    Some(Piece::Text(text)) => text.starts_with(' '),
                    _ => false,
                };
                let is_known = ["http://", "https://", "ftp://"].iter().any(|scheme| url.starts_with(scheme));
                let is_bare = is_known
                    && url.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '/')
                    && is_apart(i.checked_sub(1).and_then(|i| pieces.get(i)), true)
                    && is_apart(pieces.get(i + 1), false);
                out += &if is_bare { url.clone() } else { format!("<{url}>") };
            }
            Piece::Image { alt, title, width, target } => {
                let width = width.map_or(String::new(), |width| format!("|{width}"));
                let title = if title.is_empty() { String::new() } else { format!(" \"{title}\"") };
                out += &format!("![{alt}{width}]({}{title})", destination(target));
            }
            Piece::Note(number) => out += &format!("[^{number}]"),
        }
    }
    if place == Place::Cell { out.replace('|', "\\|") } else { out }
}

fn marks(style: Style) -> (&'static str, &'static str) {
    match style {
        Style::Strong => ("**", "**"),
        Style::Emphasis => ("*", "*"),
        Style::Deleted => ("~~", "~~"),
        Style::Underlined => ("<u>", "</u>"),
        Style::Subscript => ("<sub>", "</sub>"),
        Style::Superscript => ("<sup>", "</sup>"),
        Style::Small => ("<small>", "</small>"),
    }
}

fn destination(target: &str) -> String {
    if target.contains([' ', '(', ')']) { format!("<{target}>") } else { target.to_owned() }
}

fn code(text: &str) -> String {
    let ticks = "`".repeat(longest_ticks(text) + 1);
    // The parser takes one space off if there is one at each end.
    let is_open = |c: char| c == ' ' || c == '`';
    let has_tick = text.starts_with('`') || text.ends_with('`');
    let pad = if has_tick || text.starts_with(is_open) && text.ends_with(is_open) { " " } else { "" };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

pub(crate) fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}
