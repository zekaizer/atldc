//! Reads the wiki markup of Jira.
//!
//! The server first takes the macros out of the text, then finds the blocks by the starts of the lines, and then
//! applies one regular expression after another to a line. The rules here come from what Jira 9.12.42 shows.

use std::collections::{HashMap, HashSet};
use std::mem::take;

use crate::blocks;
use crate::markdown::one_line;
use crate::model::{self, Block, Cell, Inline, Kind, Source, Style, Target, Task, is_user, pixels, plain};
use crate::parse::decode;
use crate::svg::percent_decoded;
use crate::theme::Colour;
use crate::wiki::IMAGES;
use crate::{Converted, Files, Lost, Theme};

/// The Markdown of a Jira description or comment.
///
/// `attachments` are the names of those that the issue has: `[^a-z]` is a link only if one is called `a-z`. `file` and
/// `theme` are as for `storage_to_markdown`.
///
/// No text becomes a format or a link. A tag that the server does not know, such as `{status}`, is text, as the server
/// shows it, but a macro of another server if it has a line of its own or a parameter. An icon becomes a character, and
/// the one in `f(x)` stays text, although the server shows it.
pub fn wiki_to_markdown(wiki: &str, attachments: &[&str], file: Files<'_>, theme: &Theme) -> Converted {
    let (mut blocks, mut lost) = read(wiki, attachments, theme);
    footnotes(&mut blocks);
    targets(&mut blocks, &mut lost);
    blocks::write(&blocks, file, theme.images, lost)
}

/// How many checkboxes the Markdown of `wiki` has.
pub fn tasks(wiki: &str) -> usize {
    model::tasks(&read(wiki, &[], &Theme::default()).0)
}

fn read(wiki: &str, attachments: &[&str], theme: &Theme) -> (Vec<Block>, Lost) {
    let mut lost = Lost::default();
    let is_bad = |c: char| (c.is_control() && !matches!(c, '\t' | '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}');
    let wiki = wiki.replace("\r\n", "\n").replace('\r', "\n");
    wiki.chars().filter(|c| is_bad(*c)).for_each(|_| lost.add("control character"));
    let text: Vec<char> = wiki.chars().filter(|c| !is_bad(*c)).collect();
    let curls = curls(&text);
    let mut reader = Reader { ends: ends(&text, &curls), curls, text: &text, attachments, theme, level: 0, lost };
    (reader.body(0, text.len()), reader.lost)
}

/// How deep the macros and, in each of them, the lists can be in each other. `parse` accepts what comes out.
const MACRO_LEVELS: usize = 6;
const LIST_LEVELS: usize = 10;

/// The bytes in the name of a heading or an anchor. Each link has the name, so many links to a long one would be too much.
const LONGEST: usize = 200;

struct Reader<'t> {
    text: &'t [char],
    attachments: &'t [&'t str],
    theme: &'t Theme,
    curls: Vec<usize>,
    /// The start and the end of the end tags of each macro.
    ends: HashMap<String, Vec<(usize, usize)>>,
    /// How many macros are around.
    level: usize,
    lost: Lost,
}

/// A part of a line.
enum Piece {
    /// It can be markup.
    Char(char),
    /// It is text.
    Text(char),
    Open(Mark),
    Close(Mark),
    /// What is read already.
    Done(Part),
    /// As `Done`, but no format has it inside.
    Wall(Part),
}

enum Part {
    Inline(Inline),
    /// These end the paragraph around.
    Blocks(Vec<Block>),
}

/// `None` is fixed width.
type Mark = Option<Style>;

/// The tag of a macro.
struct Tag {
    /// As it is written: an end tag in other letters ends nothing.
    name: String,
    parameters: Option<String>,
    /// The place behind it.
    end: usize,
}

/// For each place in the text, the first `{` or `}` from there. As after a backslash, one after a line break does not
/// count: at the start of a line they are those of code.
///
/// It is the end of the text where that is a `}` that ends no tag, as another is behind it. The server takes them in
/// pairs, except at the end.
fn curls(text: &[char]) -> Vec<usize> {
    let mut curls = vec![text.len(); text.len() + 2];
    let last = text.iter().rposition(|c| *c != '}').unwrap_or_default();
    let mut is_odd = false;
    for (i, c) in text.iter().enumerate().rev() {
        curls[i] = match c {
            '}' if is_odd => text.len(),
            '{' | '}' => i,
            '\\' | '\n' => curls[i + 2],
            _ => curls[i + 1],
        };
        is_odd = *c == '}' && !is_odd && i < last;
    }
    curls
}

/// The places where an end tag can be. The server does not look at what is around it.
fn ends(text: &[char], curls: &[usize]) -> HashMap<String, Vec<(usize, usize)>> {
    let mut ends: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    let mut is_escaped = false;
    for (i, c) in text.iter().enumerate() {
        // No macro has a longer name. Such a text can be in many others, so reading each would take too long.
        if *c == '{'
            && !is_escaped
            && curls[i + 1] - i < 100
            && let Some(Tag { name, parameters: None, end }) = tag(text, curls, i, text.len())
        {
            ends.entry(name).or_default().push((i, end));
        }
        is_escaped = *c == '\\' && !is_escaped;
    }
    ends
}

/// The tag of a macro at `start`, be the macro known or not.
fn tag(text: &[char], curls: &[usize], start: usize, end: usize) -> Option<Tag> {
    let close = curls[start + 1];
    if text[..end].get(close) != Some(&'}') || "$*+-:?^_{}~".contains(text[start + 1]) {
        return None;
    }
    let inside: String = text[start + 1..close].iter().collect();
    let (name, parameters) = inside.split_once(':').map_or((inside.as_str(), None), |(name, rest)| (name, Some(rest)));
    // One line break can be in a name, a blank line cannot.
    let name = if name.contains("\n\n") { name.to_owned() } else { name.replace('\n', "") };
    Some(Tag { name, parameters: parameters.map(str::to_owned), end: close + 1 })
}

fn is_blank(c: &char) -> bool {
    matches!(c, ' ' | '\t')
}

impl Reader<'_> {
    /// The text of a macro, or all of it.
    fn body(&mut self, start: usize, end: usize) -> Vec<Block> {
        let pieces = self.pieces(start, end);
        self.blocks(pieces, false)
    }

    fn pieces(&mut self, start: usize, end: usize) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut i = start;
        while i < end {
            let c = self.text[i];
            let is_pair = c == '\\' || c == '{' && self.text[..end].get(i + 1) == Some(&'{');
            if is_pair {
                pieces.extend(self.text[i..end].iter().take(2).copied().map(Piece::Char));
                i += 2;
            } else if c == '{'
                && let Some(tag) = tag(self.text, &self.curls, i, end)
            {
                i = self.element(i, tag, end, &mut pieces);
            } else {
                pieces.push(Piece::Char(c));
                i += 1;
            }
        }
        pieces
    }

    /// Reads the macro whose tag is at `start`, and returns the place behind it. One without an end is empty.
    fn element(&mut self, start: usize, tag: Tag, limit: usize, pieces: &mut Vec<Piece>) -> usize {
        let Tag { name, parameters, end: open } = tag;
        let ends = self.ends.get(&name).map_or(&[][..], Vec::as_slice);
        let close = ends[ends.partition_point(|(place, _)| *place < open)..].first().copied();
        let close = close.filter(|(_, end)| *end <= limit);
        let name = name.to_lowercase();
        let (body, end) = close.unwrap_or((open, open));
        let options = &one_line(parameters.as_deref().unwrap_or_default());
        if name == "anchor" {
            let anchor = options.split('|').next().unwrap_or_default().trim().to_owned();
            pieces.push(Piece::Done(Part::Inline(Inline::Anchor(anchor))));
            return open;
        }
        let is_deep = self.level >= MACRO_LEVELS;
        self.level += 1;
        match name.as_str() {
            "code" | "noformat" => {
                let blocks = self.code(&name, options, &self.text[open..body].iter().collect::<String>());
                pieces.push(Piece::Wall(Part::Blocks(blocks)));
            }
            "quote" if !is_deep => {
                let blocks = self.body(open, body);
                pieces.push(Piece::Done(Part::Blocks(vec![Block::Quote(blocks)])));
            }
            "panel" if !is_deep => {
                let (kind, title) = self.panel(options);
                let body = self.body(open, body);
                pieces.push(Piece::Done(Part::Blocks(vec![Block::Callout { kind, title, body }])));
            }
            "color" if !is_deep => {
                let inner = self.pieces(open, body);
                let mut lines = lines(inner);
                // The server drops the line break before the end.
                lines.pop_if(|line| line.iter().all(|piece| matches!(piece, Piece::Char(c) if is_blank(c))));
                let parts = self.text(lines);
                let is_theme = self.theme.jira.code.as_ref().is_some_and(|own| own.0.eq_ignore_ascii_case(options));
                if !(is_theme && matches!(&parts[..], [Part::Inline(Inline::Code(_))])) {
                    self.lost.add("colour");
                }
                pieces.extend(parts.into_iter().map(Piece::Done));
            }
            _ if close.is_some() && !is_deep && self.is_macro(&name, options, start, open) => {
                self.lost.add(&format!("macro {name}"));
                let parameters = options.split('|').map(str::trim).filter(|option| !option.is_empty());
                let parameters = parameters.collect::<Vec<_>>().join(", ");
                let colon = if parameters.is_empty() { "" } else { ": " };
                let shown = Inline::Text(format!("[macro {name}{colon}{parameters}]"));
                let mut blocks = vec![Block::Paragraph(vec![shown])];
                blocks.extend(self.body(open, body));
                pieces.push(Piece::Wall(Part::Blocks(blocks)));
            }
            // The server shows the tag, and what follows as if the tag was not there.
            _ => {
                for (i, line) in self.text[start..open].split(|c| *c == '\n').enumerate() {
                    pieces.extend((i > 0).then_some(Piece::Char('\n')));
                    if !line.iter().all(is_blank) {
                        pieces.push(Piece::Wall(Part::Inline(Inline::Text(line.iter().collect()))));
                    }
                }
                self.level -= 1;
                return open;
            }
        }
        self.level -= 1;
        end
    }

    /// Whether a macro that the server does not have is meant as one: `/orders/{status}` and `/items/{status}` have none.
    fn is_macro(&self, name: &str, options: &str, start: usize, end: usize) -> bool {
        let ends_line = |c: Option<&char>| c.is_none_or(|c| *c == '\n');
        let is_alone = ends_line(self.text[..start].iter().rev().find(|c| !is_blank(c)))
            && ends_line(self.text[end..].iter().find(|c| !is_blank(c)));
        let is_name = name.starts_with(char::is_alphabetic) && !name.contains(char::is_whitespace);
        is_name && (is_alone || options.contains('='))
    }

    fn code(&mut self, name: &str, options: &str, body: &str) -> Vec<Block> {
        let mut language = None;
        let mut blocks = Vec::new();
        for option in options.split('|').map(str::trim).filter(|option| !option.is_empty()) {
            match option.split_once('=') {
                Some(("title", title)) => {
                    let title = self.title(title);
                    if !title.is_empty() {
                        self.lost.add("code title");
                        blocks.push(Block::Paragraph(vec![Inline::Styled(Style::Strong, title)]));
                    }
                }
                Some(("language" | "lang", value)) => language = Some(value),
                None if name == "code" && language.is_none() => language = Some(option),
                _ => self.lost.add("code block option"),
            }
        }
        let is_end = |line: &str| line.chars().all(|c| is_blank(&c));
        let body = body.split_once('\n').filter(|(first, _)| is_end(first)).map_or(body, |(_, body)| body);
        let body = body.rsplit_once('\n').filter(|(_, last)| is_end(last)).map_or(body, |(body, _)| body);
        let language = language.map(|language| language.replace(|c: char| c.is_whitespace() || c == '`', ""));
        let language = language.filter(|language| !language.is_empty() && language != "none");
        blocks.push(Block::Code { language, text: body.to_owned() });
        blocks
    }

    /// The kind and the title.
    fn panel(&mut self, options: &str) -> (Kind, Vec<Inline>) {
        let (mut kind, mut title) = (Kind::Panel, Vec::new());
        let callouts = &self.theme.jira.callouts;
        for option in options.split('|').map(str::trim).filter(|option| !option.is_empty()) {
            let (name, value) = option.split_once('=').unwrap_or((option, ""));
            let (name, value) = (name.trim().to_lowercase(), value.trim());
            match (name.as_str(), value.to_lowercase().as_str()) {
                ("title", _) => title = self.title(value),
                ("bgcolor", colour)
                    if let Some((known, _)) = callouts.iter().find(|(_, Colour(known))| known == colour) =>
                {
                    kind = *known;
                }
                (name, _) if name.ends_with("color") => self.lost.add("colour"),
                _ => self.lost.add("panel option"),
            }
        }
        (kind, title)
    }

    fn title(&mut self, title: &str) -> Vec<Inline> {
        let parts = self.line(title.chars().map(Piece::Char).collect());
        split(parts).0
    }

    /// `in_list` is the text of a list item, where no other list begins.
    fn blocks(&mut self, pieces: Vec<Piece>, in_list: bool) -> Vec<Block> {
        let mut blocks = Vec::new();
        // The paragraph that is not complete.
        let mut open = Vec::new();
        let mut lines = lines(pieces).into_iter().peekable();
        while let Some(line) = lines.next() {
            let start = start(&line, false);
            let is_text = matches!(start, Start::Text) || in_list && matches!(start, Start::Item(..));
            if !is_text && !open.is_empty() {
                add_paragraph(self.text(take(&mut open)), &mut blocks);
            }
            match start {
                Start::Blank => {}
                Start::Rule => blocks.push(Block::Rule),
                Start::Heading(level, length) => {
                    let mut heading = Vec::new();
                    add_paragraph(self.line(rest(line, length)), &mut heading);
                    blocks.extend(heading.into_iter().map(|block| match block {
                        Block::Paragraph(line) => Block::Heading(level, line),
                        block => block,
                    }));
                }
                Start::Quote(length) => {
                    let mut quote = Vec::new();
                    add_paragraph(self.line(rest(line, length)), &mut quote);
                    blocks.push(Block::Quote(quote));
                }
                Start::Item(..) if !in_list => {
                    let mut items = Vec::new();
                    let mut next = Some(line);
                    while let Some(line) = next {
                        match (self::start(&line, true), items.last_mut()) {
                            (Start::Item(marks, length), _) => items.push((marks, rest(line, length))),
                            (_, Some((_, item))) => {
                                item.push(Piece::Char('\n'));
                                item.extend(line);
                            }
                            _ => {}
                        }
                        next = lines.next_if(|line| !matches!(self::start(line, true), Start::Blank));
                    }
                    self.list(items, &mut blocks);
                }
                Start::Row => {
                    let mut rows = vec![line];
                    while let Some(line) = lines.next_if(|line| match self::start(line, false) {
                        Start::Blank => false,
                        Start::Row => true,
                        _ => !rows.last().is_some_and(|row| ends_with_bar(row)),
                    }) {
                        match (self::start(&line, false), rows.last_mut()) {
                            (Start::Row, _) | (_, None) => rows.push(line),
                            (_, Some(row)) => {
                                row.push(Piece::Char('\n'));
                                row.extend(line);
                            }
                        }
                    }
                    blocks.extend(self.table(rows));
                }
                Start::Item(..) | Start::Text => open.push(line),
            }
        }
        add_paragraph(self.text(open), &mut blocks);
        blocks
    }

    /// Lines that follow each other without another block between them.
    fn text(&mut self, lines: Vec<Vec<Piece>>) -> Vec<Part> {
        let mut parts = Vec::new();
        let is_shown = |part: &&Part| !matches!(part, Part::Inline(inline) if is_empty(inline));
        let is_break = |part: Option<&Part>| matches!(part, Some(Part::Inline(Inline::Break)));
        let mut ends_with_break = false;
        for (i, line) in lines.into_iter().enumerate() {
            let line = self.line(line);
            // A `\\` at one of the ends of a line is the same break as that of the line.
            if i > 0 && !ends_with_break && !is_break(line.iter().find(is_shown)) {
                parts.push(Part::Inline(Inline::Break));
            }
            ends_with_break = is_break(line.iter().rfind(is_shown));
            parts.extend(line);
        }
        parts
    }

    /// Each item is its marks and its text.
    fn list(&mut self, items: Vec<(Vec<char>, Vec<Piece>)>, blocks: &mut Vec<Block>) {
        // The lists that are open, and whether each has numbers.
        let mut open: Vec<(bool, Vec<Vec<Block>>)> = Vec::new();
        let close = |open: &mut Vec<(bool, Vec<Vec<Block>>)>, blocks: &mut Vec<Block>| {
            let Some((ordered, items)) = open.pop() else { return };
            let list = as_tasks(ordered, items);
            match open.last_mut().and_then(|(_, items)| items.last_mut()) {
                Some(item) => item.push(list),
                None => blocks.push(list),
            }
        };
        for (mut marks, item) in items {
            if marks.len() > LIST_LEVELS {
                self.lost.add("list level");
                marks.truncate(LIST_LEVELS);
            }
            let is_ordered = |mark: Option<&char>| mark == Some(&'#');
            while open.len() > marks.len() {
                close(&mut open, blocks);
            }
            if open.len() == marks.len() && open.last().is_some_and(|(ordered, _)| *ordered != is_ordered(marks.last()))
            {
                close(&mut open, blocks);
            }
            while open.len() < marks.len() {
                // A level without an item gets an empty one.
                if let Some((_, items)) = open.last_mut().filter(|(_, items)| items.is_empty()) {
                    items.push(Vec::new());
                }
                open.push((is_ordered(marks.get(open.len())), Vec::new()));
            }
            let item = self.blocks(item, true).into_iter().flat_map(paragraphs).collect();
            if let Some((_, items)) = open.last_mut() {
                items.push(item);
            }
        }
        while !open.is_empty() {
            close(&mut open, blocks);
        }
    }

    /// `None` has no cells.
    fn table(&mut self, lines: Vec<Vec<Piece>>) -> Option<Block> {
        let mut rows: Vec<Vec<(bool, Cell)>> = Vec::new();
        for line in lines {
            let mut cells = Vec::new();
            // How many bars are before the cell.
            let mut bars = 0;
            let mut cell = Vec::new();
            // The bars in a link and an image are no borders.
            let line = self.images(line);
            let line = self.links(line).into_iter().skip_while(|piece| matches!(piece, Piece::Char(c) if is_blank(c)));
            let mut is_escaped = false;
            for piece in line {
                let is_bar = matches!(piece, Piece::Char('|')) && !is_escaped;
                is_escaped = matches!(piece, Piece::Char('\\'));
                if !is_bar {
                    cell.push(piece);
                    continue;
                }
                if !cell.is_empty() {
                    cells.push((bars > 1, take(&mut cell)));
                    bars = 0;
                }
                bars += 1;
            }
            if !cell.iter().all(|piece| matches!(piece, Piece::Char(c) if c.is_whitespace())) {
                cells.push((bars > 1, cell));
            }
            let cells = cells.into_iter().map(|(is_head, cell)| {
                let blocks = self.blocks(cell, false);
                (is_head, self.cell(blocks))
            });
            rows.push(cells.collect());
        }
        let has_header = rows
            .first()
            .is_some_and(|row| row.iter().all(|(is_head, _)| *is_head) && row.iter().any(|(_, cell)| !cell.is_empty()));
        let mut cell = |(is_head, cell): (bool, Cell)| {
            if !is_head || cell.is_empty() {
                return cell;
            }
            self.lost.add("header cell");
            let is_strong = matches!(cell[..], [Inline::Styled(Style::Strong, _)]);
            if is_strong { cell } else { vec![Inline::Styled(Style::Strong, cell)] }
        };
        let mut rows = rows.into_iter();
        let header = if has_header { rows.next() } else { None };
        let header = header.map(|row| row.into_iter().map(|(_, cell)| cell).collect::<Vec<_>>());
        let rows: Vec<Vec<Cell>> = rows.map(|row| row.into_iter().map(&mut cell).collect()).collect();
        let count = rows.iter().chain(&header).map(Vec::len).max().unwrap_or_default();
        (count > 0).then(|| Block::Table { columns: vec![None; count], header, rows })
    }

    /// A cell is one line in Markdown.
    fn cell(&mut self, blocks: Vec<Block>) -> Cell {
        let mut cell = Vec::new();
        for block in blocks {
            let kind = match &block {
                Block::Paragraph(_) | Block::Plain(_) => "",
                Block::Heading(..) => "heading",
                Block::Code { .. } => "code block",
                Block::Quote(_) => "quote",
                Block::Callout { .. } => "panel",
                Block::List { .. } | Block::Tasks(_) => "list",
                Block::Table { .. } => "table",
                Block::Rule | Block::Footnotes(_) => "line",
            };
            if !kind.is_empty() {
                self.lost.add(&format!("{kind} in a table"));
            }
            let mut lines = Vec::new();
            flatten(block, &mut lines);
            for line in lines {
                if !cell.is_empty() {
                    cell.push(Inline::Break);
                }
                cell.extend(line);
            }
        }
        trim(&mut cell);
        cell
    }

    /// Reads what a line says. It has no line break in it.
    fn line(&mut self, pieces: Vec<Piece>) -> Vec<Part> {
        let pieces = self.images(pieces);
        let pieces = escapes(self.links(pieces));
        let mut pieces = dashes(self.icons(pieces));
        for (open, close, mark) in MARKS {
            pieces = pairs(pieces, open, close, *mark);
        }
        build(pieces)
    }

    fn images(&mut self, pieces: Vec<Piece>) -> Vec<Piece> {
        // For each place the first from there where options end, or where a piece cannot be in them.
        let mut ends = vec![pieces.len(); pieces.len() + 1];
        for i in (0..pieces.len()).rev() {
            ends[i] = if ends_image(&pieces, i) || char_of(&pieces[i]).is_none() { i } else { ends[i + 1] };
        }
        let mut found = Vec::new();
        let mut i = 0;
        while i < pieces.len() {
            i += match self.image(&pieces, &ends, i) {
                Some((length, image)) => {
                    found.push((i, length, vec![Piece::Done(Part::Inline(image))]));
                    length
                }
                None => 1,
            };
        }
        replace(pieces, found)
    }

    /// The image at `start` and its length. What does not look like one is text, where the server shows an error.
    fn image(&mut self, pieces: &[Piece], ends: &[usize], start: usize) -> Option<(usize, Inline)> {
        let before = start.checked_sub(1).and_then(|i| pieces.get(i));
        let is_open = matches!(pieces[start], Piece::Char('!'))
            && !matches!(before, Some(Piece::Char(c)) if *c == '\\' || c.is_alphanumeric())
            && !matches!(pieces.get(start + 1), Some(Piece::Char(c)) if c.is_whitespace());
        if !is_open {
            return None;
        }
        let name: String = pieces[start + 1..].iter().map_while(char_of).take_while(|c| !"!|\n".contains(*c)).collect();
        let mut end = start + 1 + name.chars().count();
        let mut options = String::new();
        if matches!(pieces.get(end), Some(Piece::Char('|'))) {
            let next: String = pieces[end + 1..].iter().take(12).map_while(char_of).collect();
            const OPTIONS: &[&str] =
                &["thumbnail", "width", "height", "alt", "title", "align", "border", "hspace", "vspace"];
            if !is_image(&name) && !OPTIONS.iter().any(|option| next.trim_start().starts_with(option)) {
                return None;
            }
            let start = end + 1;
            end = ends[start];
            pieces.get(end).and_then(char_of)?;
            options = pieces[start..end].iter().filter_map(char_of).collect();
        } else if !ends_image(pieces, end) || name.len() < 5 || !is_image(&name) {
            return None;
        }
        let name = decode(name.trim().trim_start_matches('^'));
        if name.is_empty() || name.contains(char::is_control) {
            return None;
        }
        let from = match url(&name) {
            Some(url) if is_web(&url) => Source::Url(url),
            Some(_) => {
                self.lost.add("image address");
                let source: String = pieces[start..=end].iter().filter_map(char_of).collect();
                return Some((end + 1 - start, Inline::Text(one_line(&source))));
            }
            None => Source::Attachment(name),
        };
        let (mut alt, mut title, mut width, mut height) = (String::new(), String::new(), None, false);
        for option in options.split(',').map(str::trim).filter(|option| !option.is_empty()) {
            let (key, value) = option.split_once('=').unwrap_or((option, ""));
            let value = value.trim().trim_matches('"');
            match key.trim() {
                "alt" => alt = one_line(&decode(value)),
                "title" => title = one_line(&decode(value)),
                "width" if pixels(value).is_some() => width = pixels(value),
                // Text behind the image can be in here: `!a.png|height=200!b c!` is one image.
                "height" if pixels(value).is_some() => height = true,
                "thumbnail" => self.lost.add("thumbnail"),
                _ => self.lost.add("image option"),
            }
        }
        // The server keeps the proportions, so a height adds nothing to a width.
        if height && width.is_none() {
            self.lost.add("image option");
        }
        Some((end + 1 - start, Inline::Image { from, alt, title, width }))
    }

    fn links(&mut self, pieces: Vec<Piece>) -> Vec<Piece> {
        let ends = brackets(&pieces);
        let mut links = Vec::new();
        let mut pieces = pieces.into_iter().enumerate();
        while let Some((i, piece)) = pieces.next() {
            let Some(end) = ends.get(&i) else {
                links.push(piece);
                continue;
            };
            let mut inner: Vec<Piece> = pieces.by_ref().take(end - i).map(|(_, piece)| piece).collect();
            inner.pop();
            match link(&inner, self.attachments) {
                Some((to, title, length)) => {
                    inner.truncate(length);
                    links.extend(self.linked(to, title, inner));
                }
                // The server shows the source and marks it as an error.
                None => {
                    links.push(Piece::Text('['));
                    links.extend(inner.into_iter().map(|piece| match piece {
                        Piece::Char(c) => Piece::Text(c),
                        piece => piece,
                    }));
                    links.push(Piece::Text(']'));
                }
            }
        }
        addresses(links)
    }

    fn linked(&mut self, to: To, title: String, content: Vec<Piece>) -> Vec<Piece> {
        let (mut line, blocks) = split(self.line(content));
        trim(&mut line);
        let text = |text: &str| Piece::Done(Part::Inline(Inline::Text(text.to_owned())));
        let inline = |inline| Piece::Done(Part::Inline(inline));
        if !title.is_empty() && !matches!(to, To::Target(..)) {
            self.lost.add("link title");
        }
        let mut pieces = match to {
            // The server shows the name of the user in place of the text.
            To::Mention(name) => vec![inline(Inline::Mention(name))],
            To::User(name) => {
                self.lost.add("user link");
                vec![text(&format!("@{name}"))]
            }
            To::Issue(key) if line.is_empty() || plain(&line) == key => vec![text(&key)],
            To::Issue(key) => {
                self.lost.add("issue link");
                line.into_iter().map(inline).chain([text(&format!(" ({key})"))]).collect()
            }
            To::Target(to, shown) => {
                let mut content = Vec::new();
                for inline in line {
                    without_links(inline, &mut content);
                }
                if content.iter().all(has_only_anchors) {
                    content.push(Inline::Text(shown));
                }
                vec![inline(Inline::Link { to, title, content })]
            }
        };
        if !blocks.is_empty() {
            pieces.push(Piece::Done(Part::Blocks(blocks)));
        }
        pieces
    }

    fn icons(&mut self, pieces: Vec<Piece>) -> Vec<Piece> {
        let mut found = Vec::new();
        let mut i = 0;
        while i < pieces.len() {
            let before = i.checked_sub(1).and_then(|i| char_of(&pieces[i]));
            let has_icon = |source: &str| has(&pieces, i, source) && !is_letter(pieces.get(i + source.len()));
            let Some((source, icon)) = ICONS.iter().find(|(source, _)| has_icon(source)) else {
                i += 1;
                continue;
            };
            // In code its characters are no marks of formats either.
            let is_icon = !is_code(source, before);
            match *source {
                "(*r)" | "(*g)" | "(*b)" if is_icon => self.lost.add("colour"),
                "(off)" if is_icon => self.lost.add("emoticon"),
                _ => {}
            }
            let shown = if is_icon { icon } else { source };
            found.push((i, source.len(), shown.chars().map(Piece::Text).collect()));
            i += source.len();
        }
        replace(pieces, found)
    }
}

/// What a line starts with, and how many pieces that takes.
enum Start {
    Blank,
    Rule,
    Heading(u8, usize),
    Quote(usize),
    Item(Vec<char>, usize),
    Row,
    Text,
}

/// `in_list` is a line that can go on with a list.
fn start(line: &[Piece], in_list: bool) -> Start {
    let blanks =
        |from: usize| line[from..].iter().take_while(|piece| char_of(piece).is_some_and(|c| is_blank(&c))).count();
    let indent = blanks(0);
    let at = |i: usize| line.get(indent + i).and_then(char_of);
    let behind = |marks: usize| indent + marks + blanks(indent + marks);
    if indent == line.len() {
        return Start::Blank;
    }
    match (at(0), at(1), at(2)) {
        (Some('|'), ..) => return Start::Row,
        (Some('h'), Some(level @ '1'..='6'), Some('.')) => return Start::Heading(level as u8 - b'0', behind(3)),
        (Some('b'), Some('q'), Some('.')) => return Start::Quote(behind(3)),
        _ => {}
    }
    let marks: Vec<char> = line[indent..].iter().map_while(char_of).take_while(|c| "*#-".contains(*c)).collect();
    let length = behind(marks.len());
    if matches!(marks.len(), 4 | 5) && length == line.len() && marks.iter().all(|c| *c == '-') {
        return Start::Rule;
    }
    let is_item = !marks.is_empty() && length > indent + marks.len() && (in_list || !marks.starts_with(&['-', '-']));
    if is_item { Start::Item(marks, length) } else { Start::Text }
}

fn rest(mut line: Vec<Piece>, length: usize) -> Vec<Piece> {
    line.split_off(length)
}

fn lines(pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    let mut lines = vec![Vec::new()];
    for piece in pieces {
        match (piece, lines.last_mut()) {
            (Piece::Char('\n'), _) | (_, None) => lines.push(Vec::new()),
            (piece, Some(line)) => line.push(piece),
        }
    }
    lines
}

fn ends_with_bar(row: &[Piece]) -> bool {
    let is_blank = |piece: &&Piece| matches!(piece, Piece::Char(c) if c.is_whitespace());
    let mut ends = row.iter().rev().skip_while(is_blank);
    matches!(ends.next(), Some(Piece::Char('|'))) && !matches!(ends.next(), Some(Piece::Char('\\')))
}

/// Whether the inline shows nothing at the end of a line.
fn is_empty(inline: &Inline) -> bool {
    matches!(inline, Inline::Text(text) if text.trim().is_empty())
}

/// Whether this shows nothing.
fn has_only_anchors(inline: &Inline) -> bool {
    match inline {
        Inline::Anchor(_) | Inline::Break => true,
        Inline::Styled(_, line) => line.iter().all(has_only_anchors),
        _ => is_empty(inline),
    }
}

fn trim(line: &mut Vec<Inline>) {
    let is_empty = |inline: &Inline| matches!(inline, Inline::Break) || is_empty(inline);
    while line.pop_if(|inline| is_empty(inline)).is_some() {}
    line.drain(..line.iter().take_while(|inline| is_empty(inline)).count());
}

/// The text of a line, and the blocks that it cannot have.
fn split(parts: Vec<Part>) -> (Vec<Inline>, Vec<Block>) {
    let (mut line, mut blocks) = (Vec::new(), Vec::new());
    for part in parts {
        match part {
            Part::Inline(inline) => line.push(inline),
            Part::Blocks(more) => blocks.extend(more),
        }
    }
    (line, blocks)
}

fn add_paragraph(parts: Vec<Part>, blocks: &mut Vec<Block>) {
    let mut line = Vec::new();
    let end = |line: &mut Vec<Inline>, blocks: &mut Vec<Block>| {
        let mut line = take(line);
        trim(&mut line);
        if !line.is_empty() {
            blocks.push(Block::Paragraph(line));
        }
    };
    for part in parts {
        match part {
            Part::Inline(inline) => line.push(inline),
            Part::Blocks(more) => {
                end(&mut line, blocks);
                blocks.extend(more);
            }
        }
    }
    end(&mut line, blocks);
}

/// Two line breaks are how the paragraphs of a list item are apart, where a blank line would end the list.
fn paragraphs(block: Block) -> Vec<Block> {
    let Block::Paragraph(line) = block else { return vec![block] };
    let mut blocks = Vec::new();
    let mut paragraph: Vec<Inline> = Vec::new();
    for inline in line {
        let last = paragraph.iter().rev().find(|inline| !is_empty(inline));
        if matches!((&inline, last), (Inline::Break, Some(Inline::Break))) {
            add_paragraph(paragraph.drain(..).map(Part::Inline).collect(), &mut blocks);
        } else {
            paragraph.push(inline);
        }
    }
    add_paragraph(paragraph.into_iter().map(Part::Inline).collect(), &mut blocks);
    blocks
}

fn as_tasks(ordered: bool, mut items: Vec<Vec<Block>>) -> Block {
    let sign = |item: &Vec<Block>| {
        let Some(Block::Paragraph(line)) = item.first() else { return None };
        let Some(Inline::Text(text)) = line.first() else { return None };
        let (sign, rest) = text.split_at_checked("☐ ".len())?;
        let done = ["☐ ", "☑ "].iter().position(|known| *known == sign)? == 1;
        let is_empty = line[1..].iter().all(|inline| matches!(inline, Inline::Anchor(_))) && rest.trim().is_empty();
        (!is_empty).then_some(done)
    };
    let Some(signs) = items.iter().map(sign).collect::<Option<Vec<bool>>>().filter(|_| !ordered) else {
        return Block::List { ordered, items };
    };
    for item in &mut items {
        if let Some(Block::Paragraph(line)) = item.first_mut()
            && let Some(Inline::Text(text)) = line.first_mut()
        {
            text.drain(.."☐ ".len());
        }
    }
    Block::Tasks(items.into_iter().zip(signs).map(|(body, done)| Task { done, body }).collect())
}

/// The lines of a block in a cell, which can have no blocks.
fn flatten(block: Block, lines: &mut Vec<Vec<Inline>>) {
    match block {
        Block::Paragraph(line) | Block::Plain(line) => lines.push(line),
        Block::Heading(_, line) => lines.push(vec![Inline::Styled(Style::Strong, line)]),
        Block::Code { text, .. } => {
            let line = |line: &str| if line.is_empty() { vec![] } else { vec![Inline::Code(line.to_owned())] };
            lines.extend(text.split('\n').map(line));
        }
        Block::Quote(blocks) => blocks.into_iter().for_each(|block| flatten(block, lines)),
        Block::Callout { title, body, .. } => {
            if !title.is_empty() {
                lines.push(vec![Inline::Styled(Style::Strong, title)]);
            }
            body.into_iter().for_each(|block| flatten(block, lines));
        }
        Block::List { ordered, items } => {
            for (i, item) in items.into_iter().enumerate() {
                flatten_item(if ordered { format!("{}. ", i + 1) } else { "- ".to_owned() }, item, lines);
            }
        }
        Block::Tasks(tasks) => {
            for task in tasks {
                flatten_item(if task.done { "☑ " } else { "☐ " }.to_owned(), task.body, lines);
            }
        }
        Block::Table { header, rows, .. } => {
            for row in header.into_iter().chain(rows) {
                let mut line = Vec::new();
                for (i, cell) in row.into_iter().enumerate() {
                    line.extend((i > 0).then(|| Inline::Text(" | ".to_owned())));
                    line.extend(cell);
                }
                lines.push(line);
            }
        }
        Block::Rule | Block::Footnotes(_) => {}
    }
}

fn flatten_item(mark: String, item: Vec<Block>, lines: &mut Vec<Vec<Inline>>) {
    let start = lines.len();
    item.into_iter().for_each(|block| flatten(block, lines));
    match lines.get_mut(start) {
        Some(line) => line.insert(0, Inline::Text(mark)),
        None => lines.push(vec![Inline::Text(mark)]),
    }
}

/// The pieces with others in the place of some, which are given by their start and length.
fn replace(pieces: Vec<Piece>, found: Vec<(usize, usize, Vec<Piece>)>) -> Vec<Piece> {
    if found.is_empty() {
        return pieces;
    }
    let mut replaced = Vec::with_capacity(pieces.len());
    let mut pieces = pieces.into_iter();
    let mut done = 0;
    for (start, length, with) in found {
        replaced.extend(pieces.by_ref().take(start - done));
        pieces.by_ref().take(length).for_each(drop);
        replaced.extend(with);
        done = start + length;
    }
    replaced.extend(pieces);
    replaced
}

fn char_of(piece: &Piece) -> Option<char> {
    match piece {
        Piece::Char(c) => Some(*c),
        _ => None,
    }
}

/// Whether the text, which is ASCII, stands at `i` and can be markup.
fn has(pieces: &[Piece], i: usize, text: &str) -> bool {
    text.chars().enumerate().all(|(k, c)| pieces.get(i + k).and_then(char_of) == Some(c))
}

fn is_letter(piece: Option<&Piece>) -> bool {
    matches!(piece, Some(Piece::Char(c)) if c.is_alphanumeric())
}

fn is_space(piece: Option<&Piece>) -> bool {
    matches!(piece, Some(Piece::Char(c)) if c.is_ascii_whitespace())
}

/// The URL that a link of this address has. The server shows an error for other schemes.
fn url(address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    let is_url = match scheme.as_str() {
        "http" | "https" | "ftp" => rest.len() > 2 && rest.starts_with("//"),
        "file" | "mailto" => !rest.is_empty(),
        _ => false,
    };
    is_url.then(|| address.replace(char::is_whitespace, "%20"))
}

/// A viewer opens an image without a click, so no other scheme may be in one.
fn is_web(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or_default();
    ["http", "https"].iter().any(|web| scheme.eq_ignore_ascii_case(web))
}

/// Whether a text between two `!` is an image and not only loud.
fn is_image(name: &str) -> bool {
    let kind = name.rsplit_once('.').map(|(_, kind)| kind.trim().to_ascii_lowercase()).unwrap_or_default();
    name.starts_with("http://") || name.starts_with("https://") || IMAGES.contains(&kind.as_str())
}

fn ends_image(pieces: &[Piece], i: usize) -> bool {
    has(pieces, i, "!")
        && !is_letter(pieces.get(i + 1))
        && i.checked_sub(1)
            .is_some_and(|i| !matches!(pieces[i], Piece::Char(c) if c.is_whitespace() || "!\\".contains(c)))
}

/// The bracket that ends what begins at each other one.
fn brackets(pieces: &[Piece]) -> HashMap<usize, usize> {
    let mut open = Vec::new();
    let mut ends = HashMap::new();
    for i in 0..pieces.len() {
        let is_escaped = i > 0 && has(pieces, i - 1, "\\");
        match pieces[i] {
            Piece::Char('\n') => open.clear(),
            Piece::Char('[') if !is_escaped => open.push(i),
            Piece::Char(']') if !is_escaped => {
                if let Some(start) = open.pop()
                    && start + 1 < i
                    && !is_space(pieces.get(start + 1))
                {
                    ends.insert(start, i);
                }
            }
            _ => {}
        }
    }
    ends
}

/// Where a link goes.
enum To {
    /// With what the link shows if it has no text.
    Target(Target, String),
    Mention(String),
    /// Markdown has no mention for this name.
    User(String),
    Issue(String),
}

/// The target and the title of the link between two brackets, and how many of the pieces are its text.
fn link(inner: &[Piece], attachments: &[&str]) -> Option<(To, String, usize)> {
    let mut bars = (0..inner.len()).filter(|i| matches!(inner[*i], Piece::Char('|')));
    let (text, second) = (bars.next(), bars.next());
    let (from, to) = (text.map_or(0, |bar| bar + 1), second.unwrap_or(inner.len()));
    let source = |from: usize, to: usize| inner[from..to].iter().map(char_of).collect::<Option<String>>();
    let mut address = String::new();
    let written = source(from, to)?;
    let chars = decode(written.trim());
    // The target in the Markdown would be another, as it is one line.
    if chars.contains(char::is_control) {
        return None;
    }
    let mut chars = chars.chars();
    while let Some(c) = chars.next() {
        address.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    let title = one_line(&decode(source(second.map_or(inner.len(), |bar| bar + 1), inner.len())?.trim()));
    // The editor of Jira keeps in the title how it shows the link.
    let title =
        if ["smart-link", "smart-card", "smart-embed"].contains(&title.as_str()) { String::new() } else { title };
    let name = |sign: char| address.strip_prefix(sign).filter(|name| !name.is_empty()).map(str::to_owned);
    let to = if let Some(name) = name('#') {
        To::Target(Target::Anchor(name.clone()), name)
    } else if let Some(name) = name('^').filter(|name| attachments.contains(&name.as_str())) {
        To::Target(Target::Attachment(name.clone()), name)
    } else if let Some(name) = name('~').filter(|name| is_user(name) && written.trim()[1..] == **name) {
        To::Mention(name)
    } else if let Some(name) = name('~') {
        To::User(name)
    } else if let Some(url) = url(&address) {
        let shown = url.strip_prefix("mailto:").unwrap_or(&url).to_owned();
        To::Target(Target::Url(url), shown)
    } else if is_issue(&address) {
        To::Issue(address)
    } else {
        return None;
    };
    Some((to, title, text.unwrap_or_default()))
}

/// Whether this has the form of an issue key, like `ABC-1`.
fn is_issue(text: &str) -> bool {
    text.split_once('-').is_some_and(|(project, number)| {
        project.len() > 1
            && project.starts_with(|c: char| c.is_ascii_uppercase())
            && project.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
    })
}

/// Markdown has no link in a link.
fn without_links(inline: Inline, line: &mut Vec<Inline>) {
    match inline {
        Inline::Link { content, .. } => content.into_iter().for_each(|inline| without_links(inline, line)),
        Inline::Styled(style, content) => {
            let mut inner = Vec::new();
            content.into_iter().for_each(|inline| without_links(inline, &mut inner));
            line.push(Inline::Styled(style, inner));
        }
        Inline::Mention(name) => line.push(Inline::Text(format!("[~{name}]"))),
        inline => line.push(inline),
    }
}

/// Makes links of the addresses that have no brackets.
fn addresses(pieces: Vec<Piece>) -> Vec<Piece> {
    const STARTS: &[&str] = &["https://", "http://", "ftp://", "file://", "mailto:"];
    let mut found = Vec::new();
    let mut i = 0;
    while i < pieces.len() {
        let before = i.checked_sub(1).and_then(|i| char_of(&pieces[i]));
        let start = if before.is_some_and(|c| c.is_ascii_alphanumeric() || "!\"'[|".contains(c)) {
            None
        } else {
            STARTS.iter().find(|start| has(&pieces, i, start))
        };
        let Some(start) = start else {
            i += 1;
            continue;
        };
        let address = pieces[i..].iter().map_while(char_of);
        let address: String = address.take_while(|c| c.is_ascii_graphic() && !"\"<>^`{}|".contains(*c)).collect();
        let address = address.trim_end_matches(|c| "!'),.;]".contains(c));
        if address.len() > start.len() {
            let shown = address.strip_prefix("mailto:").unwrap_or(address);
            let content = vec![Inline::Text(shown.to_owned())];
            // Only the address has the characters of its entities.
            let to = Target::Url(decode(address).replace(char::is_whitespace, "%20"));
            let link = Inline::Link { to, title: String::new(), content };
            found.push((i, address.len(), vec![Piece::Done(Part::Inline(link))]));
        }
        i += address.len().max(1);
    }
    replace(pieces, found)
}

/// Takes the backslashes and the entities out of the line.
fn escapes(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut found = Vec::new();
    for i in 0..pieces.len() {
        match (&pieces[i], pieces.get(i + 1).and_then(char_of)) {
            (Piece::Char('\\'), Some(c))
                if "-#*_+?^~|%{}[]()!@".contains(c) && (i == 0 || !has(&pieces, i - 1, "\\")) =>
            {
                found.push((i, 2, vec![Piece::Text(c)]));
            }
            (Piece::Char('&'), Some(_)) => {
                // The longest name that HTML has is shorter.
                let name: String =
                    pieces[i + 1..].iter().take(40).map_while(char_of).take_while(|c| !"&;".contains(*c)).collect();
                let length = name.chars().count() + 2;
                let entity = format!("&{name};");
                let character = decode(&entity);
                if has(&pieces, i + length - 1, ";") && character != entity {
                    found.push((i, length, one_line(&character).chars().map(Piece::Text).collect()));
                }
            }
            _ => {}
        }
    }
    replace(pieces, found)
}

/// The icons of the server as characters, which `markdown_to_wiki` leaves as they are.
const ICONS: &[(&str, &str)] = &[
    ("(/)", "✅"),
    ("(x)", "❌"),
    ("(!)", "⚠"),
    ("(i)", "ℹ"),
    ("(?)", "❓"),
    ("(y)", "👍"),
    ("(n)", "👎"),
    ("(+)", "➕"),
    ("(-)", "⛔"),
    ("(on)", "💡"),
    // No character looks like it.
    ("(off)", "(off)"),
    ("(*)", "★"),
    ("(*y)", "★"),
    ("(*r)", "★"),
    ("(*g)", "★"),
    ("(*b)", "★"),
    ("(flag)", "⚑"),
    ("(flagoff)", "⚐"),
    (":)", "🙂"),
    (":-)", "🙂"),
    (":(", "🙁"),
    (":-(", "🙁"),
    (";)", "😉"),
    (";-)", "😉"),
    (":D", "😃"),
    (":P", "😛"),
    (":p", "😛"),
];

/// Whether an icon is part of code like `f(x)`, `for (;;)` and `std::P`, although the server shows it.
fn is_code(icon: &str, before: Option<char>) -> bool {
    before.is_some_and(|c| match icon.starts_with('(') {
        true => c.is_alphanumeric(),
        false => c.is_ascii_alphanumeric() || "(:;".contains(c),
    })
}

/// Two and three hyphens between spaces are dashes.
fn dashes(pieces: Vec<Piece>) -> Vec<Piece> {
    let is_end = |i: Option<usize>| i.is_none_or(|i| i >= pieces.len() || is_space(pieces.get(i)));
    let mut found = Vec::new();
    let mut i = 0;
    while i < pieces.len() {
        let length = pieces[i..].iter().take_while(|piece| matches!(piece, Piece::Char('-'))).count();
        if matches!(length, 2 | 3) && is_end(i.checked_sub(1)) && is_end(Some(i + length)) {
            found.push((i, length, vec![Piece::Text(if length == 2 { '–' } else { '—' })]));
        }
        i += length.max(1);
    }
    replace(pieces, found)
}

/// The marks of each format. The order does not matter, as each looks only for its own.
const MARKS: &[(&str, &str, Mark)] = &[
    ("??", "??", Some(Style::Emphasis)),
    ("*", "*", Some(Style::Strong)),
    ("_", "_", Some(Style::Emphasis)),
    ("^", "^", Some(Style::Superscript)),
    ("~", "~", Some(Style::Subscript)),
    ("+", "+", Some(Style::Underlined)),
    ("-", "-", Some(Style::Deleted)),
    ("{{", "}}", None),
];

/// Finds the marks of a format. Next to a letter `*a*` is text, and `{*}a{*}` is not.
fn pairs(pieces: Vec<Piece>, open: &str, close: &str, mark: Mark) -> Vec<Piece> {
    let is_escaped = |i: usize| i > 0 && has(&pieces, i - 1, "\\");
    let (open_braced, close_braced) = (format!("{{{open}}}"), format!("{{{close}}}"));
    let is_sign = |i: usize, sign: &str| pieces.get(i).and_then(char_of).is_some_and(|c| sign.starts_with(c));
    // The length of the end mark at `i`.
    let end = |i: usize| {
        let is_bare = has(&pieces, i, close) && !is_letter(pieces.get(i + close.len()));
        let length = if is_bare { close.len() } else { close_braced.len() };
        (!is_escaped(i) && (is_bare || has(&pieces, i, &close_braced))).then_some(length)
    };
    // The next end mark behind a text, and the next piece that no format can have.
    let mut ends = vec![None; pieces.len() + 1];
    let mut walls = vec![pieces.len(); pieces.len() + 1];
    for i in (0..pieces.len()).rev() {
        let is_end = i > 0 && !is_space(pieces.get(i - 1)) && !is_sign(i - 1, close);
        ends[i] = if is_end { end(i).map(|length| (i, length)).or(ends[i + 1]) } else { ends[i + 1] };
        walls[i] = if matches!(pieces[i], Piece::Wall(_)) { i } else { walls[i + 1] };
    }
    if ends[0].is_none() {
        return pieces;
    }
    // The place and the length of the end mark for a text that begins at `i`.
    let text = |i: usize| {
        if i >= pieces.len() || is_space(pieces.get(i)) || is_sign(i, open) {
            return None;
        }
        // The text cannot have the mark as its second character. For the server an escaped character is several ones.
        let found = if matches!(pieces[i], Piece::Char(_)) && has(&pieces, i + 1, close) {
            end(i + 1).map(|length| (i + 1, length))
        } else {
            ends[i + 1]
        };
        found.filter(|(end, _)| walls[i] > *end)
    };
    let mut found = Vec::new();
    let mut i = 0;
    while i < pieces.len() {
        let bare = (has(&pieces, i, open) && (i == 0 || !is_letter(pieces.get(i - 1)))).then_some(open.len());
        let braced = has(&pieces, i, &open_braced).then_some(open_braced.len());
        let starts = [bare, braced].into_iter().flatten().filter(|_| !is_escaped(i));
        match starts.filter_map(|length| Some((length, text(i + length)?))).next() {
            Some((length, (end, end_length))) => {
                found.push((i, length, vec![Piece::Open(mark)]));
                found.push((end, end_length, vec![Piece::Close(mark)]));
                i = end + end_length;
            }
            None => i += 1,
        }
    }
    replace(pieces, found)
}

/// Makes the formats of the line, and its breaks.
fn build(pieces: Vec<Piece>) -> Vec<Part> {
    // Whether a break can be before `i`: a backslash up to the next space keeps it from being one.
    let mut is_clean = vec![true; pieces.len() + 1];
    for i in (0..pieces.len()).rev() {
        is_clean[i] = is_space(pieces.get(i)) || is_clean[i + 1] && !has(&pieces, i, "\\");
    }
    let mut breaks = Vec::new();
    let mut i = 0;
    while i < pieces.len() {
        let is_break = has(&pieces, i, "\\\\") && is_clean[i + 2] && (i == 0 || !has(&pieces, i - 1, "\\"));
        if is_break {
            let blanks = pieces[i + 2..].iter().take_while(|piece| is_space(Some(piece))).count();
            breaks.push((i, 2 + blanks, vec![Piece::Done(Part::Inline(Inline::Break))]));
            i += 1 + blanks;
        }
        i += 1;
    }
    let mut parts = Vec::new();
    // The formats that are open, with what is before each.
    let mut open: Vec<(Mark, Vec<Part>)> = Vec::new();
    for piece in replace(pieces, breaks) {
        match piece {
            Piece::Char(c) | Piece::Text(c) => add_char(c, &mut parts),
            Piece::Done(part) | Piece::Wall(part) => {
                if let (Part::Inline(Inline::Image { .. }), Some(Part::Inline(Inline::Text(text)))) =
                    (&part, parts.last_mut())
                {
                    // Next to a letter an image needs a character that nobody sees.
                    let length = text.trim_end_matches('\u{200b}').len();
                    text.truncate(length);
                }
                parts.push(part);
            }
            Piece::Open(mark) => open.push((mark, take(&mut parts))),
            Piece::Close(mark) => {
                // The marks of two formats can cross. What is open goes on behind the end.
                let mut again = Vec::new();
                while let Some((last, before)) = open.pop() {
                    let inner = std::mem::replace(&mut parts, before);
                    format(&last, inner, &mut parts);
                    if last == mark {
                        break;
                    }
                    again.push(last);
                }
                open.extend(
                    again
                        .into_iter()
                        .rev()
                        .enumerate()
                        .map(|(i, mark)| (mark, if i == 0 { take(&mut parts) } else { Vec::new() })),
                );
            }
        }
    }
    parts
}

fn add_char(c: char, parts: &mut Vec<Part>) {
    match parts.last_mut() {
        Some(Part::Inline(Inline::Text(text))) => text.push(c),
        Some(Part::Inline(Inline::Image { .. })) if c == '\u{200b}' => {}
        _ => parts.push(Part::Inline(Inline::Text(c.to_string()))),
    }
}

/// Puts a format around what it can have inside.
fn format(mark: &Mark, inner: Vec<Part>, parts: &mut Vec<Part>) {
    let mut line = Vec::new();
    let end = |line: &mut Vec<Inline>, parts: &mut Vec<Part>| {
        let line = take(line);
        match mark {
            _ if line.is_empty() => {}
            Some(style) => parts.push(Part::Inline(Inline::Styled(*style, line))),
            None => parts.extend(fixed_width(line).into_iter().map(Part::Inline)),
        }
    };
    for part in inner {
        match part {
            Part::Inline(inline) => line.push(inline),
            Part::Blocks(blocks) => {
                end(&mut line, parts);
                parts.push(Part::Blocks(blocks));
            }
        }
    }
    end(&mut line, parts);
}

/// Code has only text in Markdown, so the formats go around it.
fn fixed_width(line: Vec<Inline>) -> Vec<Inline> {
    let inline = |inline| match inline {
        Inline::Text(text) => Inline::Code(text),
        Inline::Styled(style, line) => Inline::Styled(style, fixed_width(line)),
        Inline::Link { to, title, content } => Inline::Link { to, title, content: fixed_width(content) },
        inline => inline,
    };
    line.into_iter().map(inline).collect()
}

/// Calls `f` with each line of the text in its order, and with whether it is a heading.
fn each_line(blocks: &mut [Block], f: &mut dyn FnMut(&mut Vec<Inline>, bool)) {
    for block in blocks {
        match block {
            Block::Paragraph(line) | Block::Plain(line) => f(line, false),
            Block::Heading(_, line) => f(line, true),
            Block::Quote(blocks) => each_line(blocks, f),
            Block::Callout { title, body, .. } => {
                f(title, false);
                each_line(body, f);
            }
            Block::List { items, .. } | Block::Footnotes(items) => items.iter_mut().for_each(|item| each_line(item, f)),
            Block::Tasks(tasks) => tasks.iter_mut().for_each(|task| each_line(&mut task.body, f)),
            Block::Table { header, rows, .. } => {
                header.iter_mut().chain(rows).flatten().for_each(|cell| f(cell, false));
            }
            Block::Code { .. } | Block::Rule => {}
        }
    }
}

/// Reads the footnotes as this crate writes them: links in raised text to the anchors of a list at the end, all in
/// their order.
fn footnotes(blocks: &mut Vec<Block>) {
    let [.., Block::Rule, Block::List { ordered: true, items }] = &blocks[..] else { return };
    let is_note = |(i, item): (usize, &Vec<Block>)| {
        let name = format!("fn{}", i + 1);
        matches!(item.first(), Some(Block::Paragraph(line)) if matches!(line.first(), Some(Inline::Anchor(anchor)) if *anchor == name))
    };
    if !items.iter().enumerate().all(is_note) {
        return;
    }
    let count = items.len();
    let mut found = Vec::new();
    each_line(blocks, &mut |line, _| references(line, false, &mut found));
    let mut next = 1;
    for number in found {
        match number {
            Some(number) if number <= next => next = next.max(number + 1),
            _ => return,
        }
    }
    if next != count + 1 {
        return;
    }
    let mut seen = HashSet::new();
    each_line(blocks, &mut |line, _| refer(line, &mut seen));
    let Some(Block::List { items, .. }) = blocks.pop() else { return };
    blocks.pop();
    let note = |mut item: Vec<Block>| {
        if let Some(Block::Paragraph(line)) = item.first_mut() {
            line.remove(0);
            trim(line);
        }
        item
    };
    blocks.push(Block::Footnotes(items.into_iter().map(note).collect()));
}

/// The number of the footnote that a link goes to.
fn note(inline: &Inline) -> Option<usize> {
    let Inline::Link { to: Target::Anchor(name), .. } = inline else { return None };
    name.strip_prefix("fn")?.parse().ok()
}

/// The numbers of the notes that the line refers to. `None` is a link that is no such reference.
fn references(line: &[Inline], is_raised: bool, found: &mut Vec<Option<usize>>) {
    for inline in line {
        match inline {
            Inline::Styled(style, line) => references(line, is_raised || matches!(style, Style::Superscript), found),
            Inline::Link { content, title, .. } => {
                if let Some(number) = note(inline) {
                    let is_own = is_raised && title.is_empty() && plain(content) == number.to_string();
                    found.push(is_own.then_some(number));
                }
            }
            _ => {}
        }
    }
}

fn refer(line: &mut [Inline], seen: &mut HashSet<usize>) {
    for inline in line {
        let number = match inline {
            Inline::Styled(Style::Superscript, line) if line.len() == 1 => note(&line[0]),
            _ => note(inline),
        };
        if let Some(number) = number {
            *inline = Inline::Footnote { number, first: seen.insert(number) };
        } else if let Inline::Styled(_, line) = inline {
            refer(line, seen);
        }
    }
}

/// Finds the headings and the anchors that the links into the text go to, and takes out what has no link.
fn targets(blocks: &mut Vec<Block>, lost: &mut Lost) {
    let mut wanted = HashSet::new();
    each_line(blocks, &mut |line, _| names(line, &mut wanted));
    let mut anchors = HashMap::new();
    let mut headings: HashMap<String, (String, usize)> = HashMap::new();
    let mut earlier: HashMap<String, usize> = HashMap::new();
    each_line(blocks, &mut |line, is_heading| {
        let text = plain(line).trim().to_owned();
        let count = earlier.entry(text.clone()).or_default();
        retain_anchors(line, &mut |name| {
            let key = key(name);
            // This is how this crate writes a link to one of several headings with the same text.
            if is_heading && name.strip_prefix("Zheading").is_some_and(|number| number.parse::<usize>().is_ok()) {
                headings.entry(key).or_insert((text.clone(), *count));
                return false;
            }
            let shown = shown(name).filter(|_| wanted.contains(&key));
            if let Some(shown) = &shown {
                name.clone_from(anchors.entry(key).or_insert(shown.clone()));
            } else {
                lost.add("anchor");
            }
            shown.is_some()
        });
        if is_heading {
            headings.entry(key(&text)).or_insert((text, *count));
            *count += 1;
        }
    });
    each_line(blocks, &mut |line, _| *line = resolve(take(line), &anchors, &headings, lost));
    remove_empty(blocks);
}

/// Takes out the anchors for which `is_wanted` is false.
fn retain_anchors(line: &mut Vec<Inline>, is_wanted: &mut dyn FnMut(&mut String) -> bool) {
    line.retain_mut(|inline| match inline {
        Inline::Anchor(name) => is_wanted(name),
        Inline::Styled(_, line) | Inline::Link { content: line, .. } => {
            retain_anchors(line, is_wanted);
            true
        }
        _ => true,
    });
}

/// The names of the links into the text, as `key` has them.
fn names(line: &[Inline], found: &mut HashSet<String>) {
    for inline in line {
        match inline {
            Inline::Link { to: Target::Anchor(name), .. } => _ = found.insert(key(name)),
            Inline::Styled(_, line) => names(line, found),
            _ => {}
        }
    }
}

/// A name without what the server takes out of the name of an anchor or a heading. It does not do so in a link.
fn key(name: &str) -> String {
    let name = String::from_utf8_lossy(&percent_decoded(name)).into_owned();
    name.replace(|c: char| c.is_whitespace() || "-_[]*^~+|".contains(c), "")
}

/// The name of an anchor in the Markdown. `markdown_to_wiki` writes `a-b` as `aZ2dZb`.
fn shown(name: &str) -> Option<String> {
    let mut shown = String::new();
    let mut rest = name;
    while let Some((before, after)) = rest.split_once('Z') {
        let code = after.split_once('Z').filter(|(code, _)| !code.contains(|c: char| c.is_ascii_uppercase()));
        let character =
            code.and_then(|(code, rest)| Some((char::from_u32(u32::from_str_radix(code, 16).ok()?)?, rest)));
        shown += before;
        shown.push(character.map_or('Z', |(character, _)| character));
        rest = character.map_or(after, |(_, rest)| rest);
    }
    shown += rest;
    let is_safe = |name: &str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c));
    [shown, name.replace(char::is_whitespace, "")].into_iter().find(|name| is_safe(name) && name.len() <= LONGEST)
}

fn resolve(
    line: Vec<Inline>,
    anchors: &HashMap<String, String>,
    headings: &HashMap<String, (String, usize)>,
    lost: &mut Lost,
) -> Vec<Inline> {
    let mut resolved = Vec::new();
    for inline in line {
        match inline {
            Inline::Link { to: Target::Anchor(name), title, content } => {
                let key = key(&name);
                let to = match (anchors.get(&key), headings.get(&key)) {
                    (Some(name), _) => Ok(Target::Anchor(name.clone())),
                    (_, Some((text, _))) if text.len() > LONGEST => Err("link to a long heading"),
                    (_, Some((text, earlier))) => Ok(Target::Heading { text: text.clone(), earlier: *earlier }),
                    _ => Err("link to a missing heading"),
                };
                match to {
                    Ok(to) => resolved.push(Inline::Link { to, title, content }),
                    Err(what) => {
                        lost.add(what);
                        if !title.is_empty() {
                            lost.add("link title");
                        }
                        resolved.extend(content);
                    }
                }
            }
            Inline::Styled(style, line) => {
                resolved.push(Inline::Styled(style, resolve(line, anchors, headings, lost)));
            }
            inline => resolved.push(inline),
        }
    }
    resolved
}

/// Removes the lines and the tables that had only anchors.
fn remove_empty(blocks: &mut Vec<Block>) {
    blocks.retain_mut(|block| match block {
        Block::Paragraph(line) | Block::Heading(_, line) => {
            trim(line);
            !line.is_empty()
        }
        Block::Quote(blocks) | Block::Callout { body: blocks, .. } => {
            remove_empty(blocks);
            true
        }
        Block::List { items, .. } | Block::Footnotes(items) => {
            items.iter_mut().for_each(remove_empty);
            true
        }
        Block::Tasks(tasks) => {
            tasks.iter_mut().for_each(|task| remove_empty(&mut task.body));
            true
        }
        Block::Table { header, rows, .. } => !rows.is_empty() || header.iter().flatten().any(|cell| !cell.is_empty()),
        _ => true,
    });
}
