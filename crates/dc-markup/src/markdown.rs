//! Writes the lines and the blocks of Markdown, which `parse` reads as they were.
//!
//! The marks also follow the strict rules of CommonMark, so that the previews of other programs show the same.

use std::collections::{HashMap, HashSet};
use std::mem::take;

use quick_xml::escape::{escape as escape_xml, resolve_html5_entity};

use crate::model::{Align, Macro, Style, pixels};
use crate::origin::{Origin, Span};
use crate::parse::{SCHEMES, becomes_link, element, label, meant, size, slugs};

/// A piece of a line. White space is text.
#[derive(Debug, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    Code(String),
    Break,
    Start(Style),
    End(Style),
    /// What a link shows is between this and `LinkEnd`.
    LinkStart,
    LinkEnd {
        target: String,
        /// Empty if there is none.
        title: String,
    },
    /// A link that shows its target, or a mail address.
    Url(String),
    Image {
        alt: String,
        /// Empty if there is none.
        title: String,
        width: Option<u32>,
        target: String,
    },
    /// Of the user with this name, for which `is_user` says yes. It is never in a link.
    Mention(String),
    /// One for which `is_notation` says yes. It is never in a link.
    Macro(Macro),
    /// A reference to the footnote of this number.
    Note(usize),
}

#[derive(PartialEq)]
enum Mark {
    Style(Style),
    /// With its target and its title. The number keeps two links to one target apart.
    Link(usize, String, String),
}

/// A line of text as it grows.
///
/// White space next to a mark goes outside of it, two marks of one style in a row become one, and a mark around nothing
/// goes away: Markdown has no way to write these.
#[derive(Default)]
pub(crate) struct Line {
    pieces: Vec<Piece>,
    /// The marks around what comes next. `None` has no effect.
    open: Vec<Option<Mark>>,
    /// The marks that `pieces` has started and not ended.
    started: Vec<Mark>,
    has_lines: bool,
    /// How often something was added.
    pub added: usize,
    /// How many letters are in `pieces`, the white space not counted. A mention or a macro counts as one.
    pub letters: usize,
    pub spans: Vec<Span>,
    /// What is between the last piece and the next one. The space comes after the breaks.
    breaks: usize,
    space: String,
    /// How many of `started` have all of this inside.
    around: usize,
}

impl Line {
    /// `has_lines` is whether a break can end a line of the source, where the space behind it is seen.
    pub fn new(has_lines: bool) -> Self {
        Line { has_lines, ..Line::default() }
    }

    /// White space of any length and kind becomes one space. `exactly` keeps an ideographic space.
    pub fn text(&mut self, text: &str) {
        if text.starts_with(char::is_whitespace) {
            self.one_space();
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return;
        }
        self.exactly(&words.join(" "));
        if text.ends_with(char::is_whitespace) {
            self.one_space();
        }
    }

    /// `text` is that of a source, where the space at the start of a line shows the levels of a log.
    pub fn with_space(&mut self, text: &str) {
        let inside = text.trim_start();
        self.white(&text[..text.len() - inside.len()], 0);
        let words = inside.trim_end();
        if !words.is_empty() {
            self.exactly(words);
            self.white(&inside[words.len()..], 0);
        }
    }

    fn one_space(&mut self) {
        let is_first = self.space.is_empty() && self.breaks == 0;
        self.white(if is_first { " " } else { "" }, 0);
    }

    fn white(&mut self, space: &str, breaks: usize) {
        let is_first = self.space.is_empty() && self.breaks == 0;
        let same = self.same();
        self.around = if is_first { same } else { same.min(self.around) };
        if breaks > 0 {
            self.space.clear();
        }
        self.space += space;
        self.breaks += breaks;
    }

    /// How many of `started` go on.
    fn same(&self) -> usize {
        self.started.iter().zip(self.open.iter().flatten()).take_while(|(a, b)| a == b).count()
    }

    /// Text that keeps its white space.
    pub fn exactly(&mut self, text: &str) {
        self.settle();
        self.append(text);
    }

    fn append(&mut self, text: &str) {
        self.count(text);
        match self.pieces.last_mut() {
            Some(Piece::Text(last)) => last.push_str(text),
            _ => self.pieces.push(Piece::Text(text.to_owned())),
        }
    }

    pub fn code(&mut self, text: &str) {
        let text = text.replace(['\n', '\r'], " ");
        if text.trim().is_empty() {
            if !text.is_empty() {
                self.one_space();
            }
            return;
        }
        self.settle();
        self.count(&text);
        match self.pieces.last_mut() {
            Some(Piece::Code(last)) => last.push_str(&text),
            _ => self.pieces.push(Piece::Code(text)),
        }
    }

    fn count(&mut self, text: &str) {
        self.letters += text.chars().filter(|c| !c.is_whitespace()).count();
    }

    pub fn piece(&mut self, piece: Piece) {
        self.settle();
        self.letters += usize::from(matches!(piece, Piece::Mention(_) | Piece::Macro(_)));
        self.pieces.push(piece);
    }

    pub fn image(&mut self, alt: &str, title: &str, width: &str, target: String) {
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.piece(Piece::Image { alt: one_line(alt), title: one_line(title), width: pixels(width), target });
    }

    pub fn line_break(&mut self) {
        self.white("", 1);
    }

    /// What follows is on another line than what is there.
    pub fn apart(&mut self) {
        if self.breaks == 0 {
            self.line_break();
        }
    }

    pub fn start(&mut self, style: Style) {
        let mark = Mark::Style(style);
        // Small text in small text is smaller.
        let adds = matches!(style, Style::Subscript | Style::Superscript | Style::Small);
        let is_new = adds || !self.open.iter().flatten().any(|open| *open == mark);
        self.open.push(is_new.then_some(mark));
    }

    /// Without a target this has no effect.
    pub fn start_link(&mut self, target: &str) {
        self.start_titled_link(target, "");
    }

    pub fn start_titled_link(&mut self, target: &str, title: &str) {
        self.open.push((!target.is_empty()).then(|| Mark::Link(self.added, target.to_owned(), title.to_owned())));
    }

    pub fn has_target(&self) -> bool {
        self.pieces.iter().any(|piece| matches!(piece, Piece::LinkStart | Piece::Mention(_)))
    }

    /// The text without a mark, for code.
    pub fn shown(&self) -> String {
        let shown = |piece: &Piece| match piece {
            Piece::Text(text) | Piece::Code(text) | Piece::Url(text) => text.clone(),
            Piece::Break => " ".to_owned(),
            Piece::Image { alt, .. } => alt.clone(),
            Piece::Mention(name) => format!("@{name}"),
            Piece::Macro(shown) => shown.to_string(),
            Piece::Note(number) => format!("[{number}]"),
            Piece::Start(_) | Piece::End(_) | Piece::LinkStart | Piece::LinkEnd { .. } => String::new(),
        };
        self.pieces.iter().map(shown).collect()
    }

    pub fn in_link(&self) -> bool {
        self.open.iter().flatten().any(|open| matches!(open, Mark::Link(..)))
    }

    /// Ends the last mark.
    pub fn end(&mut self) {
        self.open.pop();
    }

    fn settle(&mut self) {
        self.added += 1;
        let (space, breaks) = (take(&mut self.space), take(&mut self.breaks));
        let same = if !space.is_empty() || breaks > 0 { self.same().min(self.around) } else { self.same() };
        self.close(same);
        if !self.pieces.is_empty() {
            self.pieces.extend((0..breaks).map(|_| Piece::Break));
            // Two breaks in a row are tags.
            if !space.is_empty() && (breaks == 0 || breaks == 1 && self.has_lines) {
                self.append(&space);
            }
        }
        for mark in self.open.iter().flatten().skip(same) {
            let (piece, mark) = match mark {
                Mark::Style(style) => (Piece::Start(*style), Mark::Style(*style)),
                Mark::Link(number, target, title) => {
                    (Piece::LinkStart, Mark::Link(*number, target.clone(), title.clone()))
                }
            };
            self.pieces.push(piece);
            self.started.push(mark);
        }
    }

    /// Ends all marks but the first `keep`.
    fn close(&mut self, keep: usize) {
        while self.started.len() > keep {
            match self.started.pop() {
                Some(Mark::Link(_, target, title)) => match &self.pieces[..] {
                    [.., Piece::LinkStart, Piece::Text(text)]
                        if title.is_empty()
                            && (*text == target || target.strip_prefix("mailto:") == Some(text) && is_mail(text)) =>
                    {
                        let url = Piece::Url(text.clone());
                        self.pieces.truncate(self.pieces.len() - 2);
                        self.pieces.push(url);
                    }
                    _ => self.pieces.push(Piece::LinkEnd { target, title }),
                },
                Some(Mark::Style(style)) => self.pieces.push(Piece::End(style)),
                None => {}
            }
        }
    }

    pub fn finish(mut self) -> Vec<Piece> {
        self.close(0);
        self.pieces
    }
}

/// What a line is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Role {
    /// A paragraph, which can have more lines.
    Paragraph,
    /// A paragraph at the start of a quote.
    Quote,
    /// A paragraph at the start of a list item.
    Item,
    /// A paragraph after a checkbox.
    Task,
    Heading,
    /// The title of a callout.
    Title,
    Cell,
}

/// The Markdown of a line that `Line` made.
///
/// The pieces start and end with neither white space nor a break. No text is next to another one, and no white space is
/// next to the inside of a mark. `known` has a `^` if the document has footnotes.
pub(crate) fn line(pieces: &[Piece], role: Role, known: &str) -> String {
    let bits = bits(pieces, role);
    let partners = partners(&bits, known);
    let mut out = String::new();
    // Whether a line of the source starts here.
    let mut is_start = true;
    let mut has_bracket = false;
    // Where a parenthesis is behind a label.
    let mut behind_labels = Vec::new();
    for (i, (bit, link)) in bits.iter().enumerate() {
        match bit {
            Bit::Text(text) => {
                let at = match role {
                    _ if !is_start => At::Inside,
                    _ if i > 0 => At::Line,
                    Role::Paragraph | Role::Title => At::Block,
                    Role::Quote => At::Quote,
                    Role::Item => At::Item,
                    Role::Task | Role::Heading | Role::Cell => At::Inside,
                };
                // With these the note or the label would be a link or, at the start of a line, the note a definition, and
                // the link a callout.
                let is_changed = match bits[..i] {
                    [(Bit::LinkStart, _)] if role == Role::Quote => text.starts_with('!'),
                    [(Bit::Note(_), _)] | [.., (Bit::Break, _), (Bit::Note(_), _)] => text.starts_with(['(', ':']),
                    [.., (Bit::Note(_), _)] => text.starts_with('('),
                    _ => false,
                };
                if matches!(bits[..i], [.., (Bit::Label(_), _)]) && text.starts_with('(') {
                    behind_labels.push(out.len());
                }
                out.extend(is_changed.then_some('\\'));
                let place = Place {
                    at,
                    before: out.chars().next_back(),
                    after: bits.get(i + 1).and_then(|(bit, _)| bit.first()),
                    marks: &partners[i],
                    in_link: *link > 0,
                    in_heading: role == Role::Heading,
                };
                out += &escape(text, place);
                has_bracket |= text.contains('[');
            }
            Bit::Url(url) => {
                // In brackets that are open no address becomes a link by itself.
                let is_bare = !has_bracket
                    && is_bare(url)
                    && (out.is_empty() || out.ends_with([' ', '\t', '\n', '(']) || out.ends_with("<br>"))
                    && ends_address(&bits[i + 1..]);
                out += &if is_bare { (*url).to_owned() } else { format!("<{url}>") };
            }
            Bit::Mark(mark, _) => out += mark,
            Bit::Code(text) | Bit::Markup(text) | Bit::Label(text) => out += text,
            Bit::LinkStart => out.push('['),
            Bit::Note(number) => out += &format!("[^{number}]"),
            Bit::BreakTag => out += "<br>",
            Bit::Break => out.push('\n'),
        }
        is_start = matches!(bit, Bit::Break);
    }
    // From the last one, as a backslash there is a part of what is behind the label before it.
    for at in behind_labels.into_iter().rev() {
        if becomes_link(&out[at..], false) {
            out.insert(at, '\\');
        }
    }
    let is_block = !matches!(role, Role::Task | Role::Heading | Role::Cell);
    // Each line can begin a footnote.
    let is_note = |line: &str| {
        let parts = line.strip_prefix("[^").and_then(|rest| rest.split_once(']'));
        parts.is_some_and(|(name, rest)| !name.is_empty() && !name.contains([' ', '\t']) && rest.starts_with(':'))
    };
    // With a backslash before its bracket a link would be none, and its target and title Markdown.
    let is_link = |line: &[(Bit<'_>, usize)]| matches!(line, [(Bit::LinkStart, _), ..]);
    let links = bits.split(|(bit, _)| matches!(bit, Bit::Break)).map(is_link);
    let line = |(i, (line, is_link)): (usize, (&str, bool))| match line.split_at_checked(1) {
        Some((start, rest)) if (is_block || i > 0) && is_note(line) => {
            if is_link {
                format!("{start}\\{rest}")
            } else {
                format!("\\{line}")
            }
        }
        _ => line.to_owned(),
    };
    let mut out = out.split('\n').zip(links).enumerate().map(line).collect::<Vec<_>>().join("\n");
    if is_block && is_definition(&out) {
        // With a backslash before its bracket a label would be none.
        let start = if let Some((Bit::Label(text), _)) = bits.first() { text.len() } else { 0 };
        out.insert(start, '\\');
    }
    if role == Role::Cell { out.replace('|', "\\|") } else { out }
}

/// Whether the Markdown of a paragraph begins with what can be the definition of a link.
fn is_definition(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('[') else { return false };
    let mut is_escaped = false;
    let end = rest.find(|c| {
        let is_bracket = !is_escaped && matches!(c, '[' | ']');
        is_escaped = !is_escaped && c == '\\';
        is_bracket
    });
    let Some((label, rest)) = end.map(|end| rest.split_at(end)) else { return false };
    let Some(rest) = rest.strip_prefix("]:").map(str::trim_ascii_start) else { return false };
    let end = if rest.starts_with('<') { rest.find('>') } else { rest.find(|c: char| c.is_ascii_whitespace()) };
    let after = &rest[end.unwrap_or(rest.len())..];
    let after = after.trim_start_matches(['>', ' ', '\t']);
    // After the target only a title can be in the line.
    !label.trim().is_empty() && !rest.is_empty() && (after.is_empty() || after.starts_with(['\n', '"', '\'', '(']))
}

/// A piece of a line in its form.
enum Bit<'p> {
    Text(&'p str),
    /// Of a format, and whether it starts there.
    Mark(&'static str, bool),
    /// With its backticks.
    Code(String),
    /// The bracket before what a link shows.
    LinkStart,
    /// The end of a link with its target, or an image.
    Markup(String),
    Url(&'p str),
    /// A mention or a macro.
    Label(String),
    Note(usize),
    /// `<br>`
    BreakTag,
    /// The end of a line of the source.
    Break,
}

impl Bit<'_> {
    fn first(&self) -> Option<char> {
        match self {
            Bit::Text(text) | Bit::Mark(text, _) => text.chars().next(),
            Bit::Code(text) | Bit::Markup(text) => text.chars().next(),
            Bit::Url(_) | Bit::BreakTag => Some('<'),
            Bit::LinkStart | Bit::Label(_) | Bit::Note(_) => Some('['),
            Bit::Break => Some('\n'),
        }
    }

    fn last(&self) -> Option<char> {
        match self {
            Bit::Text(text) | Bit::Mark(text, _) => text.chars().next_back(),
            Bit::Code(text) | Bit::Markup(text) => text.chars().next_back(),
            Bit::Url(_) | Bit::BreakTag => Some('>'),
            Bit::LinkStart => Some('['),
            Bit::Label(_) | Bit::Note(_) => Some(']'),
            Bit::Break => Some('\n'),
        }
    }
}

/// Each with the number of the link that it is in, or 0.
fn bits(pieces: &[Piece], role: Role) -> Vec<(Bit<'_>, usize)> {
    let marks = marks(pieces);
    let has_lines = !matches!(role, Role::Heading | Role::Title | Role::Cell);
    let mut bits = Vec::new();
    let (mut link, mut links) = (0, 0);
    // An HTML tag alone in the first line would make the lines after it HTML.
    let mut is_tag = false;
    for (i, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Text(text) => bits.push((Bit::Text(text), link)),
            // In a cell the first backslash would escape the second one, and the bar end the cell. In a link the bracket
            // would make it a definition, and nothing in code can be escaped.
            Piece::Code(text) if role == Role::Cell && text.contains("\\|") || link > 0 && text.contains("]:") => {
                bits.push((Bit::Mark("<code>", true), link));
                bits.push((Bit::Text(text), link));
                bits.push((Bit::Mark("</code>", false), link));
            }
            Piece::Code(text) => bits.push((Bit::Code(code(text)), link)),
            Piece::Break => {
                // A line without text would end the paragraph.
                let is_break = |i: Option<usize>| i.and_then(|i| pieces.get(i)) == Some(&Piece::Break);
                let is_one = !is_break(i.checked_sub(1)) && !is_break(Some(i + 1));
                let is_end = has_lines && link == 0 && !is_tag && is_one;
                bits.push((if is_end { Bit::Break } else { Bit::BreakTag }, link));
            }
            Piece::Start(_) | Piece::End(_) => bits.push((Bit::Mark(marks[i], matches!(piece, Piece::Start(_))), link)),
            Piece::LinkStart => {
                bits.push((Bit::LinkStart, 0));
                links += 1;
                link = links;
            }
            Piece::LinkEnd { target: url, title } => {
                link = 0;
                bits.push((Bit::Markup(format!("]({})", target(url, title))), 0));
            }
            Piece::Url(url) if fits_in_angles(url) => bits.push((Bit::Url(url), link)),
            Piece::Url(url) => {
                links += 1;
                bits.push((Bit::LinkStart, 0));
                bits.push((Bit::Text(url), links));
                bits.push((Bit::Markup(format!("]({})", target(url, ""))), 0));
            }
            // The parser would take the end of the text for the width, and `[![a] b` at the start of a quote for a callout.
            Piece::Image { alt, title, width, target }
                if width.is_none() && size(alt).1.is_some()
                    || role == Role::Quote && i == 1 && link > 0 && alt.contains(']') =>
            {
                is_tag = true;
                let mut tag = "<img".to_owned();
                let width = width.map_or(String::new(), |width| width.to_string());
                for (name, value) in [("src", target), ("alt", alt), ("title", title), ("width", &width)] {
                    if !value.is_empty() {
                        // In a cell this backslash would escape that of the bar.
                        let value = escape_xml(one_line(value)).replace("\\|", "\\&#124;");
                        tag += &format!(" {name}=\"{value}\"");
                    }
                }
                bits.push((Bit::Markup(tag + ">"), link));
            }
            Piece::Image { alt, title, width, target: url } => {
                let width = width.map_or(String::new(), |width| format!("|{width}"));
                let after = width.chars().next().or(Some(']'));
                let place = Place { before: Some('['), after, marks: "`", in_link: true, ..Place::default() };
                bits.push((Bit::Markup(format!("![{}{width}]({})", escape(alt, place), target(url, title))), link));
            }
            Piece::Mention(name) => bits.push((Bit::Label(format!("[~{name}]")), link)),
            Piece::Macro(shown) => bits.push((Bit::Label(shown.to_string()), link)),
            Piece::Note(number) => bits.push((Bit::Note(*number), link)),
        }
    }
    bits
}

/// The marks that each `Start` and `End` becomes.
fn marks(pieces: &[Piece]) -> Vec<&'static str> {
    let mut marks = vec![""; pieces.len()];
    let mut open = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Start(_) => open.push(i),
            Piece::End(style) => {
                let Some(start) = open.pop() else { continue };
                (marks[start], marks[i]) = mark(pieces, start, i, *style);
            }
            _ => {}
        }
    }
    marks
}

fn mark(pieces: &[Piece], start: usize, end: usize, style: Style) -> (&'static str, &'static str) {
    let (before, after) = (pieces[..start].iter().rev(), pieces[end + 1..].iter());
    let inside = &pieces[start + 1..end];
    // By the rules without `cjk_friendly_emphasis`, which few parsers have.
    let fits = |outside: Option<char>, inside: Option<char>| {
        inside.is_some_and(|c| c.is_alphanumeric() || !c.is_whitespace() && is_apart(outside))
    };
    let (mut can_be_star, mut can_be_line) = (true, true);
    // Parsers with `~~` look past it for the character next to a mark, others do not. Inside it can be a tag.
    for skips in [false, true] {
        let before = side(before.clone(), true, skips);
        let after = side(after.clone(), false, skips);
        for skips in [false, true] {
            can_be_star &= fits(before, side(inside.iter(), false, skips));
            can_be_star &= fits(after, side(inside.iter().rev(), true, skips));
        }
        can_be_line &= is_apart(before) && is_apart(after);
    }
    let is_star = |piece: Option<&Piece>| {
        let style = match piece {
            Some(Piece::Start(style) | Piece::End(style)) => style,
            _ => return false,
        };
        matches!(style, Style::Strong | Style::Emphasis)
    };
    let touches = [before.clone().next(), inside.first(), inside.last(), after.clone().next()].into_iter().any(is_star);
    match style {
        Style::Strong if can_be_star => ("**", "**"),
        Style::Strong => ("<strong>", "</strong>"),
        Style::Emphasis if can_be_star && !touches => ("*", "*"),
        Style::Emphasis if can_be_star && can_be_line => ("_", "_"),
        Style::Emphasis => ("<em>", "</em>"),
        Style::Deleted if can_be_star => ("~~", "~~"),
        Style::Deleted => ("<del>", "</del>"),
        Style::Underlined => ("<u>", "</u>"),
        Style::Subscript => ("<sub>", "</sub>"),
        Style::Superscript => ("<sup>", "</sup>"),
        Style::Small => ("<small>", "</small>"),
        Style::Marked => ("<mark>", "</mark>"),
    }
}

/// Whether a mark next to `c` can have a sign on its other side. `None` is an end of the line.
fn is_apart(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || c.is_ascii_punctuation())
}

/// The first character of the pieces, or the last one of those in reverse, where any sign stands for the mark of a piece.
/// `skips` is whether `~` does not count.
fn side<'p>(pieces: impl Iterator<Item = &'p Piece>, is_reverse: bool, skips: bool) -> Option<char> {
    let is_text = |c: &char| !skips || *c != '~';
    for (count, piece) in pieces.enumerate() {
        let c = match piece {
            // Next to a letter no mark has to work, so too much to skip counts as one.
            _ if count == 8 => Some('a'),
            Piece::Text(text) if is_reverse => text.chars().rev().find(is_text),
            Piece::Text(text) => text.chars().find(is_text),
            Piece::Break => Some('\n'),
            Piece::Start(Style::Deleted) | Piece::End(Style::Deleted) if skips => None,
            _ => Some('<'),
        };
        if c.is_some() {
            return c;
        }
    }
    None
}

/// For each text what `Place::marks` needs.
fn partners(bits: &[(Bit<'_>, usize)], known: &str) -> Vec<String> {
    let mut partners = vec![known.to_owned(); bits.len()];
    let mut add = |i: usize, sign: char, is_seen: bool| {
        if is_seen && !partners[i].contains(sign) {
            partners[i].push(sign);
        }
    };
    let before = |i: usize| i.checked_sub(1).and_then(|i| bits[i].0.last());
    let after = |i: usize| bits.get(i + 1).and_then(|(bit, _)| bit.first());
    let runs_of = |(i, (bit, _)): (usize, &(Bit<'_>, usize))| match bit {
        Bit::Text(text) => runs(&text.chars().collect::<Vec<_>>(), before(i), after(i)),
        _ => Vec::new(),
    };
    let runs: Vec<Vec<Run>> = bits.iter().enumerate().map(runs_of).collect();
    // A format in a link makes no pair with a sign outside of it. Code does.
    let key = |sign: char, link: usize| (sign, if sign == '`' { 0 } else { link });

    let mut brackets = HashSet::new();
    let mut open: HashMap<(char, usize), usize> = HashMap::new();
    for (i, (bit, link)) in bits.iter().enumerate() {
        match bit {
            Bit::Text(text) => {
                for sign in "*_~".chars() {
                    add(i, sign, open.get(&(sign, *link)).is_some_and(|count| *count > 0));
                }
                add(i, '[', brackets.contains(link));
                let is_mail = |bit: &Bit<'_>| matches!(bit, Bit::Code(code) if code.contains('@'));
                // The mark of a format can be a part of the address too.
                let next = bits[i + 1..].iter().find(|(bit, _)| !matches!(bit, Bit::Mark(..)));
                add(i, '@', next.is_some_and(|(bit, _)| is_mail(bit)));
                brackets.extend(text.contains('[').then_some(*link));
            }
            Bit::Mark(mark, is_start) => {
                let count = open.entry((mark.chars().next().unwrap_or_default(), *link)).or_default();
                *count = if *is_start { *count + 1 } else { count.saturating_sub(1) };
            }
            _ => {}
        }
    }
    // What could begin a format or code gets a backslash if an end comes after it, so the ends need none.
    let mut ends = HashSet::new();
    // The mark that each bit is in, or 0. `parse` keeps what is in single tildes, but no mark that only starts or ends
    // there.
    let mut inside = Vec::new();
    let mut started = vec![0];
    for (i, (bit, _)) in bits.iter().enumerate() {
        match bit {
            Bit::Mark(_, true) => started.push(i + 1),
            Bit::Mark(_, false) => _ = started.pop(),
            _ => {}
        }
        inside.push(started.last().copied().unwrap_or_default());
    }
    let mut tildes: HashMap<usize, HashSet<usize>> = HashMap::new();
    let key_of = |run: &Run, link| key(if (run.mark, run.length) == ('~', 1) { '1' } else { run.mark }, link);
    for (i, (bit, link)) in bits.iter().enumerate().rev() {
        match bit {
            Bit::Text(_) => {
                "*_~`".chars().for_each(|sign| add(i, sign, ends.contains(&key(sign, *link))));
                let has_double = runs[i].iter().any(|run| (run.mark, run.length) == ('~', 2));
                let is_crossed = tildes.get(link).is_some_and(|others| others.iter().any(|other| *other != inside[i]));
                add(i, '~', is_crossed || has_double && ends.contains(&key('1', *link)));
                if runs[i].iter().any(|run| run.can_close && (run.mark, run.length) == ('~', 1)) {
                    tildes.entry(*link).or_default().insert(inside[i]);
                }
                ends.extend(runs[i].iter().filter(|run| run.can_close).map(|run| key_of(run, *link)));
            }
            // The start of a format can look like an end too.
            Bit::Mark(mark, true) => {
                let sign = mark.chars().next().unwrap_or_default();
                ends.extend(can_open(sign, after(i), before(i)).then(|| key(sign, *link)));
            }
            Bit::Code(_) => {
                ends.insert(key('`', 0));
            }
            Bit::Markup(text) if text.contains('`') => {
                ends.insert(key('`', 0));
            }
            Bit::Url(url) if url.contains('`') => {
                ends.insert(key('`', 0));
            }
            _ => {}
        }
    }
    partners
}

/// Where a text begins.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) enum At {
    /// The first text of a block.
    Block,
    /// The first text of a list item.
    Item,
    /// The first text of a quote.
    Quote,
    /// After a line break in a paragraph.
    Line,
    /// After other text, or where Markdown has no blocks, like a heading and a table cell.
    #[default]
    Inside,
}

/// What is around a text that `escape` gets.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Place<'p> {
    pub at: At,
    /// The characters next to the text in the Markdown. `None` is an end of the block.
    pub before: Option<char>,
    pub after: Option<char>,
    /// Those of ``*_~`[`` that stand elsewhere in the paragraph, as marks or in other texts, and could make a pair with
    /// one here. `^` stands for footnotes in the document, and `@` for code after the text that can end a mail address.
    pub marks: &'p str,
    /// The text of a link or an image.
    pub in_link: bool,
    pub in_heading: bool,
}

/// The text with a backslash before each character that Markdown would not read as text.
///
/// The text is one line. In a table cell the caller still has to escape each `|`.
pub(crate) fn escape(text: &str, place: Place<'_>) -> String {
    debug_assert!(!text.contains(['\n', '\r']), "{text:?}");
    let line: Vec<char> = text.chars().collect();
    let mut escaped = vec![false; line.len()];
    let start = line.iter().take_while(|c| matches!(c, ' ' | '\t')).count();
    if place.at != At::Inside && start < line.len() {
        for i in block_start(&line[start..], place.at, place.after) {
            escaped[start + i] = true;
        }
    }
    if place.in_heading && place.after.is_none() {
        // Signs at the end belong to the mark of the heading.
        let end = line.iter().rposition(|c| *c != '#').map_or(0, |last| last + 1);
        if end < line.len() && (end == 0 || matches!(line[end - 1], ' ' | '\t')) {
            escaped[end] = true;
        }
    }
    pairs(&line, &place, &mut escaped);
    let has_target = |(i, c): (usize, &char)| *c == ']' && is_target(&line[i + 1..], true);
    // The first of these brackets gets a backslash, so the other needs one too.
    let has_note = |(i, c): (usize, &char)| *c == '[' && place.marks.contains('^') && is_note(&line[i + 1..]);
    let is_label = |rest: &[char]| is_mention(rest, place.after) || is_macro(rest, place.after);
    let has_label = |(i, c): (usize, &char)| *c == '[' && is_label(&line[i + 1..]);
    let is_unbalanced = place.in_link
        && (!is_balanced(&line)
            || line.iter().enumerate().any(|sign| has_target(sign) || has_note(sign) || has_label(sign)));
    let last_end = line.iter().rposition(|c| *c == '>');
    // The last character that a mail address cannot have.
    let last_other = line.iter().rposition(|c| !c.is_ascii_graphic());
    let mut opened = place.marks.contains('[');
    for (i, c) in line.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| line[i]).or(place.before);
        let after = line.get(i + 1).copied().or(place.after);
        let rest = &line[i + 1..];
        escaped[i] |= match c {
            '\\' => after.is_some_and(|c| c.is_ascii_punctuation() || c == '\n'),
            '[' => {
                opened = true;
                is_unbalanced || is_note(rest) && place.marks.contains('^') || is_label(rest)
            }
            ']' => is_unbalanced || opened && is_target(rest, place.after.is_some()),
            '!' => rest.is_empty() && after == Some('['),
            '<' => {
                let can_end = last_end.is_some_and(|end| end > i) || place.after.is_some();
                let is_mail = place.marks.contains('@') && last_other.is_none_or(|last| last < i);
                can_end && (is_tag(rest, place.after) || is_link(rest, place.in_link) || is_mail)
            }
            '&' => is_entity(rest),
            '@' if is_mail_end(rest) => true,
            // Other links in a link are text.
            ':' | '.' | '@' if place.in_link => false,
            ':' => is_address(&line[..i], rest),
            '.' => is_host(&line[..i], rest, place.before),
            '@' => before.is_some_and(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c)) && is_mail_host(rest),
            _ => false,
        };
    }
    let mut text = String::new();
    for (c, escaped) in line.iter().zip(escaped) {
        text.extend(escaped.then_some('\\'));
        text.push(*c);
    }
    text
}

/// The names of tags that `parse` keeps as text, but that make the lines from there HTML.
const STARTS_HTML: &[&str] = &["basefont", "frame", "frameset", "menuitem", "noframes", "param"];

/// The places of what makes the line another block than a paragraph.
fn block_start(line: &[char], at: At, after: Option<char>) -> std::ops::Range<usize> {
    // Whether the block or the line of the source ends with it.
    let ends = matches!(after, None | Some('\n'));
    let first = line[0];
    let run = line.iter().take_while(|c| **c == first).count();
    let marks = line.iter().filter(|c| !c.is_whitespace());
    let only = |signs: &str| ends && marks.clone().all(|c| signs.contains(*c));
    // Whether a mark of this length stands alone.
    let alone = |length: usize| line.get(length).map_or(ends, |c| matches!(c, ' ' | '\t'));
    // The mark of an item can be a part of it.
    let is_ruler = "-*_".contains(first)
        && only(&first.to_string())
        && marks.clone().count() >= if at == At::Item { 2 } else { 3 };
    let is_escaped = match first {
        '#' => run <= 6 && alone(run),
        '>' => true,
        '`' | '~' if run >= 3 => return 0..run,
        // What is left of the run could begin or end a format.
        '*' | '_' if is_ruler => return 0..run,
        '=' => at == At::Line && only("=") && run == marks.count(),
        '-' | '*' | '+' => alone(1) || is_ruler || first == '-' && at == At::Line && only("-|:"),
        '|' | ':' => at == At::Line && only("-|:") && line.contains(&'-'),
        '0'..='9' => {
            let digits = line.iter().take_while(|c| c.is_ascii_digit()).count();
            // In a paragraph only a list from 1 begins, also as `01.`, and not with an empty item.
            let is_one = line[..digits].iter().skip_while(|c| **c == '0').eq(&['1']) && line.len() > digits + 1;
            let begins = digits <= 9 && (at != At::Line || is_one);
            let is_mark = begins && matches!(line.get(digits), Some('.' | ')')) && alone(digits + 1);
            return if is_mark { digits..digits + 1 } else { 0..0 };
        }
        '[' => {
            let end = line.iter().position(|c| *c == ']').unwrap_or_default();
            let (label, rest) = (&line[1..end.max(1)], line.get(end + 1..).unwrap_or_default());
            let is_task = at == At::Item && matches!(label, [' ' | 'x' | 'X']) && matches!(rest, [] | [' ' | '\t', ..]);
            let is_callout = at == At::Quote && line.get(1) == Some(&'!');
            is_task || is_callout
        }
        '<' => match line.get(1) {
            Some('!' | '?') => true,
            _ => {
                // Alone in its line any tag makes the lines after it HTML.
                let end = line.iter().position(|c| *c == '>');
                let is_alone = at != At::Line && after == Some('\n') && end.is_some_and(|end| end + 1 == line.len());
                name(&line[1..]).is_some_and(|(name, rest)| {
                    let starts_html = is_known(&name) || STARTS_HTML.contains(&name.to_ascii_lowercase().as_str());
                    let is_whole = match rest {
                        [] => ends,
                        [' ' | '\t' | '>', ..] | ['/', '>', ..] => true,
                        _ => false,
                    };
                    (starts_html || is_alone) && is_whole
                })
            }
        },
        _ => false,
    };
    0..usize::from(is_escaped)
}

/// Marks what could begin a format or code, if something after it can end that.
fn pairs(line: &[char], place: &Place<'_>, escaped: &mut [bool]) {
    let runs = runs(line, place.before, place.after);
    // The last run of each mark that can end a format, and of each length of backticks.
    let mut ends: HashMap<(char, usize), usize> = HashMap::new();
    for run in &runs {
        if run.can_close {
            ends.insert(run.key(), run.start);
        }
    }
    for run in &runs {
        let has_partner = place.marks.contains(run.mark);
        let begins = run.can_open && ends.get(&run.key()).is_some_and(|end| *end > run.start);
        // What this crate reads as text in single tildes stays text.
        let begins = begins && (run.mark, run.length) != ('~', 1);
        // Next to the same sign it would make a longer mark.
        let touches = run.start == 0 && place.before == Some(run.mark)
            || run.start + run.length == line.len() && place.after == Some(run.mark);
        if begins || touches || has_partner && (run.can_open || run.can_close) {
            escaped[run.start..run.start + run.length].fill(true);
        }
    }
    // Inside of code a backslash is text, so each backtick after one would end the code of a single one.
    let end = runs.iter().rposition(|run| run.mark == '`' && run.length > 1 && escaped[run.start]);
    for run in runs[..end.unwrap_or_default()].iter().filter(|run| run.mark == '`' && run.length == 1) {
        escaped[run.start] = true;
    }
}

struct Run {
    mark: char,
    start: usize,
    length: usize,
    can_open: bool,
    can_close: bool,
}

impl Run {
    fn key(&self) -> (char, usize) {
        (self.mark, if self.mark == '`' { self.length } else { 0 })
    }
}

/// The marks of formats and of code in a line. They count as such where a parser could see it so.
fn runs(line: &[char], first: Option<char>, last: Option<char>) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut i = 0;
    while let Some(mark) = line.get(i).copied() {
        let length = line[i..].iter().take_while(|c| **c == mark).count();
        if "*_~`".contains(mark) {
            let before = i.checked_sub(1).map(|i| line[i]).or(first);
            let after = line.get(i + length).copied().or(last);
            let can_open = |before, after: Option<char>| match (mark, length) {
                ('`', _) => true,
                ('~', 1) => !after.is_none_or(char::is_whitespace),
                ('~', 3..) => false,
                _ => can_open(mark, before, after),
            };
            let (can_open, can_close) = (can_open(before, after), can_open(after, before));
            runs.push(Run { mark, start: i, length, can_open, can_close });
        }
        i += length;
    }
    runs
}

/// Whether a format can start with a mark between these, or end with it between them in reverse. Between a letter and a
/// sign it can if a letter of Chinese, Japanese or Korean is next to it. What is beyond a `~` counts, and is not known.
fn can_open(mark: char, before: Option<char>, after: Option<char>) -> bool {
    let is_letter = before.is_some_and(|c| if mark == '_' { c.is_alphanumeric() } else { c.is_ascii_alphanumeric() });
    let is_sign = after.is_some_and(|c| c.is_ascii_punctuation() && c != '~');
    !after.is_none_or(char::is_whitespace) && !(is_letter && (mark == '_' || is_sign))
}

fn is_balanced(line: &[char]) -> bool {
    let mut depth = 0;
    line.iter().all(|c| {
        depth += match c {
            '[' => 1,
            ']' => -1,
            _ => 0,
        };
        depth >= 0
    }) && depth == 0
}

/// Whether what follows a `[` refers to one of the footnotes, whose names are numbers.
fn is_note(rest: &[char]) -> bool {
    let digits = rest.iter().skip(1).take_while(|c| c.is_ascii_digit()).count();
    rest.first() == Some(&'^') && digits > 0 && rest.get(digits + 1) == Some(&']')
}

/// Whether what follows a `[` can make it a mention, be the name one that a user can have or not. What is after the text
/// can be a part of the name.
fn is_mention(rest: &[char], after: Option<char>) -> bool {
    let Some((&'~', name)) = rest.split_first() else { return false };
    let first = name.first().copied().or(after);
    first.is_some_and(|c| !c.is_whitespace() && !matches!(c, '~' | ']')) && (name.contains(&']') || after.is_some())
}

/// Whether what follows a `[` can make it a macro. What is after the text can be a part of the notation, if it does not
/// have what the notation cannot have.
fn is_macro(rest: &[char], after: Option<char>) -> bool {
    if !rest.starts_with(&['m', 'a', 'c', 'r', 'o', ' ']) {
        return false;
    }
    let rest = rest.iter().collect::<String>().replace('\\', "\\\\");
    // What is in it can get a backslash of its own.
    let escaped = rest.replace("[macro ", "\\[macro ").replace("[~", "\\[~");
    let is_one = |rest: &str| match label(rest) {
        Some(label) => meant(label).is_some(),
        None => after.is_some_and(|c| !"[<`".contains(c)),
    };
    is_one(&rest) || is_one(&escaped) || is_one(&escaped.replace("](", "\\]("))
}

/// Whether what follows a `]` is the target of a link. `goes_on` is whether something is after the text.
fn is_target(rest: &[char], goes_on: bool) -> bool {
    let Some((&'(', rest)) = rest.split_first() else { return false };
    let skip = |rest: &[char], is: &mut dyn FnMut(&char) -> bool| rest.iter().take_while(|c| is(c)).count();
    let rest = &rest[skip(rest, &mut |c| c.is_ascii_whitespace())..];
    // Parsers have a limit for the brackets in each other.
    let mut depth = 0;
    let length = skip(rest, &mut |c| {
        depth += usize::from(*c == '(');
        !c.is_ascii_whitespace() && *c != ')' && *c != '<' && depth <= 32
    });
    let rest = &rest[length + skip(&rest[length..], &mut |c| c.is_ascii_whitespace())..];
    rest.first().map_or(goes_on, |c| depth <= 32 && matches!(c, ')' | '<' | '"' | '\'' | '('))
}

/// Whether what follows a `<` makes it a tag that `parse` does not keep as it is, or a comment. `after` is what is next to
/// the text.
fn is_tag(rest: &[char], after: Option<char>) -> bool {
    if matches!(rest, ['!', c, ..] if c.is_ascii_alphabetic() || "-[".contains(*c)) || rest.starts_with(&['?']) {
        return true;
    }
    let Some((name, rest)) = name(rest) else { return false };
    let is_changed = || match rest.iter().position(|c| matches!(c, '<' | '>')) {
        Some(end) if rest[end] == '>' => {
            is_known(&name) || is_in_value(&rest[..end]) || has_signs(&rest[..end].iter().collect::<String>())
        }
        _ => true,
    };
    match rest {
        // Only a line break can go on with the tag.
        [] => after == Some('\n'),
        ['>', ..] => is_known(&name),
        ['/', rest @ ..] => matches!(rest, [] | ['>', ..]) && is_changed(),
        [' ' | '\t', rest @ ..] => {
            let next = rest.iter().find(|c| !c.is_whitespace());
            next.is_none_or(|c| c.is_ascii_alphabetic() || "_:/>".contains(*c)) && is_changed()
        }
        _ => false,
    }
}

/// Whether what follows a `<` is an address of any scheme that ends with a `>`, or goes on after the text.
/// Outside of links and images `parse` keeps one of a scheme that no link has.
fn is_link(rest: &[char], in_link: bool) -> bool {
    let length = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || "+.-".contains(**c)).count();
    // There this `:` gets the backslash.
    if length < 2 || rest.get(length) != Some(&':') || !in_link && is_address(&rest[..length], &rest[length + 1..]) {
        return false;
    }
    let inside: String = rest.iter().take_while(|c| !matches!(c, '>' | '<') && !c.is_ascii_whitespace()).collect();
    match rest.get(inside.chars().count()) {
        None => true,
        Some('>') => {
            in_link
                || SCHEMES.iter().any(|scheme| inside[..length].eq_ignore_ascii_case(scheme))
                || inside.strip_prefix("attachment:").is_some_and(|name| !name.is_empty())
                || has_signs(&inside)
        }
        Some(_) => false,
    }
}

/// Whether the value of an attribute goes on after this part of a tag. A `>` in it does not end the tag.
fn is_in_value(tag: &[char]) -> bool {
    let mut quote = None;
    let mut before = None;
    for c in tag.iter().filter(|c| !c.is_whitespace()) {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && before == Some(&'=') && matches!(c, '"' | '\'') {
            quote = Some(c);
        }
        before = Some(c);
    }
    quote.is_some()
}

/// Whether a tag has something that gets a backslash or a mark, which would show in it.
fn has_signs(tag: &str) -> bool {
    tag.contains(|c: char| "*_~`[]\\&@".contains(c)) || tag.contains("://") || tag.contains("www.")
}

/// The name of the tag after its `<`, and what follows that.
fn name(rest: &[char]) -> Option<(String, &[char])> {
    let rest = rest.strip_prefix(&['/']).unwrap_or(rest);
    let length = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '-').count();
    let (name, after) = rest.split_at(length);
    name.first().is_some_and(char::is_ascii_alphabetic).then(|| (name.iter().collect(), after))
}

/// Whether `parse` does not keep the tag as text.
fn is_known(name: &str) -> bool {
    element(name).is_some() || name.eq_ignore_ascii_case("svg")
}

/// Whether what follows an `&` makes it an entity. A number that stands for no character is one too.
fn is_entity(rest: &[char]) -> bool {
    let name = rest.iter().take(32).take_while(|c| c.is_ascii_alphanumeric() || **c == '#').collect::<String>();
    let is_number = |digits: &str, longest: usize, base: u32| {
        (1..=longest).contains(&digits.len()) && digits.chars().all(|c| c.is_digit(base))
    };
    rest.get(name.len()) == Some(&';')
        && match name.strip_prefix('#') {
            Some(number) => match number.strip_prefix(['x', 'X']) {
                Some(number) => is_number(number, 6, 16),
                None => is_number(number, 7, 10),
            },
            None => resolve_html5_entity(&name).is_some(),
        }
}

/// Whether a `:` between these makes a link without marks.
fn is_address(before: &[char], rest: &[char]) -> bool {
    let word: String = before.iter().rev().take(6).take_while(|c| c.is_ascii_alphabetic()).collect();
    ["ptth", "sptth", "ptf"].contains(&word.to_ascii_lowercase().as_str())
        && matches!(rest, ['/', '/', host, ..] if is_host_char(*host))
}

/// The parser takes marks and signs outside of ASCII too.
fn is_host_char(c: char) -> bool {
    !c.is_whitespace() && !c.is_ascii_punctuation()
}

/// Whether the `.` after `www` makes a link without marks.
fn is_host(before: &[char], rest: &[char], first: Option<char>) -> bool {
    let Some(before) = before.strip_suffix(&['w', 'w', 'w']) else { return false };
    let host = rest.iter().take_while(|c| is_host_char(**c) || "-_.".contains(**c));
    before.last().copied().or(first).is_none_or(|c| c.is_whitespace() || "*_~([>".contains(c))
        && host.into_iter().any(|c| *c == '.')
}

/// Whether what follows an `@` makes a mail address, which is a link without marks.
fn is_mail_host(rest: &[char]) -> bool {
    let host = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(**c)).collect::<String>();
    host.trim_end_matches(['.', '-', '_']).contains('.')
}

/// Whether what follows an `@` can be the end of a mail address in angle brackets.
fn is_mail_end(rest: &[char]) -> bool {
    let host = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || "-.".contains(**c)).count();
    host > 0 && rest.get(host) == Some(&'>')
}

/// After a line break in a target, a title or a text, the rest would be Markdown that its author has chosen.
pub(crate) fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

/// The target of a link or an image between its brackets.
fn target(url: &str, title: &str) -> String {
    let (url, title) = (one_line(url), one_line(title));
    let text = |text: &str, marks: &str| {
        let chars = text.chars().collect::<Vec<_>>();
        let mut escaped = String::new();
        for (i, c) in chars.iter().enumerate() {
            let is_escape = *c == '\\' && chars.get(i + 1).is_some_and(char::is_ascii_punctuation);
            // The parser resolves an entity before a backslash. It takes `\\"` for a sign of the title.
            let entity = match c {
                '&' if is_entity(&chars[i + 1..]) => "&amp;",
                '\\' if i + 1 == chars.len() => "&#92;",
                _ => "",
            };
            if !entity.is_empty() {
                escaped += entity;
                continue;
            }
            escaped.extend((marks.contains(*c) || is_escape).then_some('\\'));
            escaped.push(*c);
        }
        escaped
    };
    let is_bare = !url.is_empty() && !url.starts_with('<') && !url.contains([' ', '(', ')']);
    let url = if is_bare { text(&url, "") } else { format!("<{}>", text(&url, "<>")) };
    if title.is_empty() { url } else { format!("{url} \"{}\"", text(&title, "\"")) }
}

fn code(text: &str) -> String {
    let ticks = "`".repeat(longest_ticks(text) + 1);
    // The parser takes one space off if there is one at each end.
    let is_open = |c: char| c == ' ' || c == '`';
    let has_tick = text.starts_with('`') || text.ends_with('`');
    let pad = if has_tick || text.starts_with(is_open) && text.ends_with(is_open) { " " } else { "" };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// Whether every parser takes the whole address as a link without marks.
fn is_bare(url: &str) -> bool {
    let Some(rest) = ["http://", "https://"].iter().find_map(|scheme| url.strip_prefix(scheme)) else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host.chars().all(|c| c.is_ascii_alphanumeric() || "-.:".contains(c))
        && rest.chars().all(|c| c.is_ascii_alphanumeric() || "-._:/?#@$&+,;=%!'".contains(c))
        && rest.ends_with(|c: char| c.is_ascii_alphanumeric() || "/-=#%+$".contains(c))
}

/// Whether an address without marks ends where these bits begin.
fn ends_address(rest: &[(Bit<'_>, usize)]) -> bool {
    match rest {
        [] | [(Bit::Break | Bit::BreakTag, _), ..] => true,
        [(Bit::Text(text), _), rest @ ..] => {
            let text = text.trim_start_matches(|c| "?!.,:)".contains(c));
            text.starts_with([' ', '\t']) || text.is_empty() && rest.is_empty()
        }
        _ => false,
    }
}

/// Whether `<address>` is a link that shows what it goes to.
fn fits_in_angles(address: &str) -> bool {
    is_mail(address)
        || SCHEMES.iter().any(|scheme| address.split(':').next() == Some(scheme))
            && !address.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\\".contains(c))
            && !has_entity(address)
}

fn is_mail(address: &str) -> bool {
    let is = |text: &str, signs: &str| {
        !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || signs.contains(c))
    };
    let is_label = |part: &str| is(part, "-") && !part.starts_with('-') && !part.ends_with('-');
    address.split_once('@').is_some_and(|(name, host)| is(name, ".+-_") && host.split('.').all(is_label))
}

fn has_entity(text: &str) -> bool {
    text.split('&').skip(1).any(|part| is_entity(&part.chars().take(40).collect::<Vec<_>>()))
}

/// A block of Markdown.
pub(crate) struct Part {
    pub shape: Shape,
    pub text: String,
    /// Only the reader of the storage format gives it.
    pub origin: Origin,
}

impl Part {
    pub fn new(shape: Shape, text: String) -> Self {
        Part { shape, text, origin: Origin::default() }
    }
}

pub(crate) enum Shape {
    Paragraph,
    Heading,
    List {
        sign: Sign,
        /// The number of the next item. Without numbers it says nothing.
        next: u64,
        is_tight: bool,
        /// Whether it can start right after a line of text.
        interrupts: bool,
    },
    Quote,
    Table,
    Rule,
    Code,
}

/// All of the Markdown.
///
/// The parser drops a U+FEFF at the start, and what follows it has no escapes for the start of a block.
pub(crate) fn document(parts: &[Part]) -> String {
    let text = join(parts, false);
    match text.strip_prefix('\u{feff}') {
        Some(rest) => format!("&#65279;{rest}"),
        // Viewers hide what is between two of these at the start of a file.
        None if matches!(parts.first(), Some(Part { shape: Shape::Rule, .. })) => text.replacen("---", "***", 1),
        None => text,
    }
}

/// With a blank line between any two blocks of a list, all its items are paragraphs. So `is_tight` has them only where
/// two blocks would become one.
pub(crate) fn join(parts: &[Part], is_tight: bool) -> String {
    let mut text = String::new();
    let mut before: Option<&Part> = None;
    for part in parts {
        let runs_on = matches!(
            (before.map(|before| &before.shape), &part.shape),
            (Some(Shape::Paragraph), Shape::Paragraph)
                | (Some(Shape::List { .. } | Shape::Quote | Shape::Table), Shape::Paragraph | Shape::Table)
                | (Some(Shape::Quote), Shape::Quote)
                | (
                    Some(Shape::Paragraph | Shape::List { .. } | Shape::Quote | Shape::Table),
                    Shape::List { interrupts: false, .. }
                )
        );
        // The parser takes the backslash out of a `\|` in the line before a table.
        let mut is_apart = !is_tight
            || runs_on
            || matches!(part.shape, Shape::Table) && before.is_some_and(|before| before.text.contains("\\|"));
        if let Some(before) = before.filter(|_| !is_apart)
            && let Some(tag) = lone_tag(&before.text)
        {
            // It would make the lines after it HTML.
            if is_known(&tag) {
                is_apart = true;
            } else {
                text.insert(text.len() - before.text.len(), '\\');
            }
        }
        text += match before {
            None => "",
            Some(_) if is_apart => "\n\n",
            Some(_) => "\n",
        };
        text += &part.text;
        before = Some(part);
    }
    text
}

/// The name of the tag that a block of text consists of. With an unknown one, more of them can be there.
fn lone_tag(text: &str) -> Option<String> {
    let inside: Vec<char> = text.strip_prefix('<')?.strip_suffix('>')?.chars().collect();
    let (name, rest) = name(&inside)?;
    let is_one = !rest.contains(&'>') || !is_known(&name);
    (is_one && matches!(rest.first(), None | Some(' ' | '/' | '>'))).then_some(name)
}

/// What is before the text of an item, or after its number.
#[derive(Clone, Copy)]
pub(crate) enum Sign {
    Dash,
    Star,
    Dot,
    Parenthesis,
}

impl Sign {
    /// That of a list right after `parts`. With the sign of a list before it, the two would be one.
    pub fn after(parts: &[Part], is_ordered: bool) -> Self {
        let before = parts.last().map(|part| &part.shape);
        match (is_ordered, before) {
            (true, Some(Shape::List { sign: Sign::Dot, .. })) => Sign::Parenthesis,
            (true, _) => Sign::Dot,
            (false, Some(Shape::List { sign: Sign::Dash, .. })) => Sign::Star,
            (false, _) => Sign::Dash,
        }
    }

    fn with_number(self, number: u64) -> String {
        match self {
            Sign::Dash => "-".to_owned(),
            Sign::Star => "*".to_owned(),
            Sign::Dot => format!("{number}."),
            Sign::Parenthesis => format!("{number})"),
        }
    }
}

pub(crate) struct Item {
    /// Of a task. `None` is an item without a box.
    pub is_done: Option<bool>,
    pub parts: Vec<Part>,
}

/// `first` is the number of the first item, also if the list shows none.
pub(crate) fn list(sign: Sign, first: u64, items: Vec<Item>, is_tight: bool) -> Part {
    let start = items.first().and_then(|item| item.parts.first()).map(|part| &part.shape);
    let shape = Shape::List {
        sign,
        next: first + items.len() as u64,
        is_tight,
        interrupts: matches!(start, Some(Shape::Paragraph | Shape::Heading)) && first == 1,
    };
    let items =
        items.into_iter().zip(first..).map(|(item, number)| self::item(&sign.with_number(number), item, is_tight));
    Part::new(shape, items.collect::<Vec<_>>().join(if is_tight { "\n" } else { "\n\n" }))
}

pub(crate) fn checkbox(is_done: bool) -> &'static str {
    if is_done { "[x]" } else { "[ ]" }
}

fn item(sign: &str, Item { is_done, mut parts }: Item, is_tight: bool) -> String {
    for part in &mut parts {
        // After a line of text `---` makes a heading of it.
        if let Shape::Rule = part.shape {
            part.text = "***".to_owned();
        }
    }
    let width = sign.len() + 1;
    let pad = " ".repeat(width);
    let start = match parts.first().map(|part| &part.shape) {
        Some(Shape::Paragraph) => " ".to_owned(),
        Some(Shape::Heading) if is_done.is_none() => " ".to_owned(),
        // The sign of a task is a line of text.
        Some(Shape::List { interrupts: false, .. }) if is_done.is_some() => format!("\n\n{pad}"),
        _ => format!("\n{pad}"),
    };
    let task = is_done.map(|is_done| format!(" {}", checkbox(is_done))).unwrap_or_default();
    format!("{sign}{task}{start}{}", indent(&join(&parts, is_tight), width)).trim_end().to_owned()
}

/// The rows of a table. The first one is the header.
pub(crate) fn table(mut rows: Vec<Vec<String>>, columns: &[Option<Align>]) -> String {
    // With a text before the table, a first line like the second one would make a header of that text.
    let is_rule = |cell: &String| cell.contains('-') && cell.chars().all(|c| "-:".contains(c));
    if let Some(header) = rows.first_mut().filter(|header| header.iter().all(is_rule))
        && let Some(cell) = header.first_mut()
    {
        cell.insert(0, '\\');
    }
    // The parser fills the other rows. Doing so here would make a very long text of a small table.
    if let Some(header) = rows.first_mut() {
        header.resize(columns.len(), String::new());
    }
    let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let rule = columns.iter().map(|align| match align {
        None => "---",
        Some(Align::Left) => ":--",
        Some(Align::Center) => ":-:",
        Some(Align::Right) => "--:",
    });
    let mut lines: Vec<String> = rows.into_iter().map(line).collect();
    lines.insert(1, line(rule.map(str::to_owned).collect()));
    lines.join("\n")
}

/// The text of the footnote with this number.
pub(crate) fn note(number: usize, inside: &[Part]) -> Part {
    let start = if matches!(inside.first(), Some(Part { shape: Shape::Paragraph, .. })) { " " } else { "\n    " };
    let text = format!("[^{number}]:{start}{}", indent(&join(inside, false), 4));
    Part::new(Shape::Paragraph, text.trim_end().to_owned())
}

/// The name in each `{#name}` of a text. It is an anchor if a link goes to it, and else text.
pub(crate) fn like_anchors(text: &str) -> impl Iterator<Item = &str> {
    text.split("{#").skip(1).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name)
}

/// How links name each of the headings: by its text or, if an earlier one has the same, by the anchor that it has on
/// GitHub.
pub(crate) fn heading_names(headings: &[String]) -> Vec<String> {
    let mut taken = HashSet::new();
    let name = |(text, slug): (&String, String)| {
        let is_first = !taken.contains(text);
        taken.extend([slug.clone(), text.clone()]);
        if is_first { text.clone() } else { slug }
    };
    headings.iter().zip(slugs(headings)).map(name).collect()
}

/// Each line of `text` ends with a line feed.
pub(crate) fn fence(info: &str, text: &str) -> String {
    // The info string after backticks cannot have one.
    let (mark, space) = if info.contains('`') { ('~', " ") } else { ('`', "") };
    let longest = text.split(|c| c != mark).map(str::len).max().unwrap_or_default();
    let marks = mark.to_string().repeat(longest.max(2) + 1);
    let info = info.trim().replace('\\', "\\\\").replace('&', "&amp;").replace('\n', "&#10;").replace('\r', "&#13;");
    let end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    format!("{marks}{space}{info}\n{text}{end}{marks}")
}

pub(crate) fn quote(text: &str) -> String {
    let line = |line: &str| if line.is_empty() { ">".to_owned() } else { format!("> {line}") };
    text.trim_end_matches('\n').split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// Of all lines but the first, which stands after a marker.
fn indent(text: &str, width: usize) -> String {
    let pad = " ".repeat(width);
    let line = |(i, line): (usize, &str)| match line {
        line if i == 0 || line.is_empty() => line.to_owned(),
        line => format!("{pad}{line}"),
    };
    text.split('\n').enumerate().map(line).collect::<Vec<_>>().join("\n")
}
