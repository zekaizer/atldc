//! Writes the wiki markup of Jira.
//!
//! The server applies one regular expression after another to a line, so what a character means depends on the
//! line around it. The rules here come from what Jira 9.12.42 shows.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem;

use crate::model::{Block, Cell, Inline, Kind, Source, Style, Target, is_user, lines, plain, tasks};
use crate::parse::parse;
use crate::theme::Colour;
use crate::{Body, Draw, Image, Lost, Theme, wiki_read};

/// A Jira description or comment in wiki markup. An error is Markdown that is nested too deep.
///
/// No text becomes a macro, a link or a format.
///
/// `file`, `draw` and `theme` are as for `markdown_to_storage`.
pub fn markdown_to_wiki(
    markdown: &str,
    file: &dyn Fn(&str) -> Option<Vec<u8>>,
    draw: Draw<'_>,
    theme: &Theme,
) -> Result<Body, String> {
    let (blocks, lost, images) = parse(markdown, file, draw, theme.images)?;
    Ok(write(blocks, lost, images, theme))
}

fn write(blocks: Vec<Block>, lost: Lost, mut images: Vec<Image>, theme: &Theme) -> Body {
    let mut writer = Writer { headings: Headings::of(&blocks), lost, ..Writer::new(theme) };
    let tasks = tasks(&blocks);
    writer.blocks(blocks);
    writer.end_line();
    // The title of a panel has only the text of an image.
    images.retain(|image| writer.attachments.contains(&image.name));
    // Jira has no tasks: a sign stands before the text, and `wiki_to_markdown` knows most of them.
    if tasks > 0 {
        for _ in wiki_read::tasks(&writer.text)..tasks {
            writer.lost.add("checkbox");
        }
    }
    Body { text: writer.text, lost: writer.lost, images, users: writer.users, ..Body::default() }
}

/// How the names of images end.
pub const IMAGES: &[&str] = &["apng", "avif", "bmp", "gif", "ico", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp"];

/// The server shows an error for any other name.
const LANGUAGES: &[&str] = &[
    "actionscript",
    "ada",
    "applescript",
    "bash",
    "c",
    "c#",
    "c++",
    "cpp",
    "css",
    "erlang",
    "go",
    "groovy",
    "haskell",
    "html",
    "java",
    "javascript",
    "js",
    "json",
    "lua",
    "none",
    "nyan",
    "objc",
    "perl",
    "php",
    "python",
    "r",
    "rainbow",
    "ruby",
    "scala",
    "sql",
    "swift",
    "visualbasic",
    "xml",
    "yaml",
];

struct Writer<'a> {
    theme: &'a Theme,
    text: String,
    /// The names of the images that `text` has as attachments.
    attachments: HashSet<String>,
    /// As in `Body`.
    users: BTreeSet<String>,
    lost: Lost,
    /// The line at the end of the text, while a paragraph of the same item can still join it.
    open: Option<(Place, Vec<Inline>)>,
    /// The marks of the list around, `*#` in the second level.
    marker: String,
    at: At,
    /// How many quotes are around.
    quotes: usize,
    /// Whether each paragraph needs the mark of a quote.
    marked: bool,
    panel: bool,
    /// How many headings are written.
    heading: usize,
    headings: Headings,
}

/// What the text ends with.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Start,
    Marker,
    Table,
    Block,
}

/// Where a line is.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// A line of its own, where all marks of blocks count.
    Line,
    /// After the mark of a list: another mark of a list is text there.
    Item,
    Cell,
    /// After other markup, where no mark of a block counts.
    Inside,
    /// The title of a panel, where a backslash goes away and escapes nothing.
    Title,
}

impl<'a> Writer<'a> {
    fn new(theme: &'a Theme) -> Self {
        Self {
            theme,
            text: String::new(),
            attachments: HashSet::new(),
            users: BTreeSet::new(),
            lost: Lost::default(),
            open: None,
            marker: String::new(),
            at: At::Start,
            quotes: 0,
            marked: false,
            panel: false,
            heading: 0,
            headings: Headings::default(),
        }
    }

    fn blocks(&mut self, blocks: Vec<Block>) {
        let (mut after_list, mut numbered) = (false, false);
        for block in blocks {
            // A list that is inside another goes on after other blocks, which then belong to its last item.
            if !self.marker.is_empty() {
                match &block {
                    Block::List { ordered: true, .. } => {
                        if mem::replace(&mut numbered, true) {
                            self.lost.add("list start number");
                        }
                        after_list = true;
                    }
                    Block::List { .. } | Block::Tasks(_) => after_list = true,
                    _ if mem::take(&mut after_list) => self.lost.add("text after a nested list"),
                    _ => {}
                }
            }
            self.block(block);
        }
    }

    fn block(&mut self, block: Block) {
        match block {
            Block::Paragraph(line) | Block::Plain(line) => self.paragraph(line),
            Block::Heading(level, line) => {
                let anchor = self.headings.anchors.get(&self.heading).map(|name| format!("{{anchor:{name}}}"));
                self.heading += 1;
                let line = self.line(&line, Place::Inside);
                self.next();
                self.text += &format!("h{level}. {}{line}", anchor.unwrap_or_default());
            }
            Block::Code { language, text } => self.code(language, text),
            Block::Quote(blocks) => self.quote(blocks),
            Block::Callout { kind, title, body } => self.callout(kind, title, body),
            Block::List { ordered, items } => {
                self.list(if ordered { '#' } else { '*' }, items.into_iter().map(|item| (String::new(), item)));
            }
            Block::Tasks(tasks) => {
                let sign = |done| if done { "☑ " } else { "☐ " }.to_owned();
                self.list('*', tasks.into_iter().map(|task| (sign(task.done), task.body)));
            }
            Block::Table { columns, header, rows } => {
                if columns.iter().any(Option::is_some) {
                    self.lost.add("table alignment");
                }
                self.table(header, rows);
            }
            Block::Rule => {
                self.next();
                self.text += "----";
            }
            Block::Footnotes(notes) => {
                self.next();
                self.text += "----\n";
                self.at = At::Start;
                let anchor = |i| format!("{{anchor:fn{}}}", i + 1);
                self.list('#', notes.into_iter().enumerate().map(|(i, note)| (anchor(i), note)));
            }
        }
    }

    /// Goes to where the next block begins. A blank line would end the list around.
    fn next(&mut self) {
        self.end_line();
        self.text += match self.at {
            At::Start | At::Marker => "",
            _ if self.marker.is_empty() => "\n\n",
            _ => "\n",
        };
        self.at = At::Block;
    }

    fn end_line(&mut self) {
        if let Some((place, line)) = self.open.take() {
            let line = self.line(&line, place);
            self.text += &line;
            self.at = At::Block;
        }
    }

    fn paragraph(&mut self, mut line: Vec<Inline>) {
        if line.iter().all(|inline| matches!(inline, Inline::Text(text) if text.trim_ascii().is_empty())) {
            return;
        }
        if self.marked || self.marker.is_empty() {
            let line = self.line(&line, if self.marked { Place::Inside } else { Place::Line });
            self.next();
            self.text += if self.marked { "bq. " } else { "" };
            self.text += &line;
        } else if let Some((_, open)) = &mut self.open {
            if !open.is_empty() {
                open.extend([Inline::Break, Inline::Break]);
            }
            open.append(&mut line);
        } else {
            let place = if self.at == At::Marker { Place::Item } else { Place::Line };
            self.next();
            self.open = Some((place, line));
        }
    }

    /// Each item is what stands before its text, and its blocks.
    fn list(&mut self, mark: char, items: impl Iterator<Item = (String, Vec<Block>)>) {
        let level = self.marker.len();
        let marked = mem::take(&mut self.marked);
        for (i, (before, item)) in items.enumerate() {
            if i == 0 && level == 0 {
                self.next();
            } else {
                self.end_line();
                self.text.push('\n');
            }
            self.marker.truncate(level);
            self.marker.push(mark);
            // Without the space the mark of an empty item is text.
            self.text += &format!("{} {before}", self.marker);
            self.at = At::Marker;
            if !before.is_empty() {
                self.open = Some((Place::Inside, Vec::new()));
            }
            self.blocks(item);
        }
        self.marker.truncate(level);
        self.marked = marked;
        self.at = if self.at == At::Table { At::Table } else { At::Block };
    }

    fn quote(&mut self, blocks: Vec<Block>) {
        self.quotes += 1;
        if self.quotes == 1 {
            self.body("{quote}", blocks, "{quote}");
        } else {
            // The macro cannot contain itself. The mark `bq.` is for one paragraph.
            let shown = |block: &Block| matches!(block, Block::Paragraph(_) | Block::Plain(_) | Block::Quote(_));
            if self.quotes > 2 || !blocks.iter().all(shown) {
                self.lost.add("nested quote");
            }
            let marked = mem::replace(&mut self.marked, true);
            self.blocks(blocks);
            self.marked = marked;
        }
        self.quotes -= 1;
    }

    fn callout(&mut self, kind: Kind, title: Vec<Inline>, mut body: Vec<Block>) {
        if kind == Kind::Expand {
            self.lost.add("<details>");
        }
        if self.panel {
            // The macro cannot contain itself.
            self.lost.add("nested panel");
            if !title.is_empty() {
                body.insert(0, Block::Paragraph(vec![Inline::Styled(Style::Strong, title)]));
            }
            return self.quote(body);
        }
        self.lost.add_labels(&title);
        if title.iter().any(|inline| !matches!(inline, Inline::Text(_) | Inline::Mention(_) | Inline::Macro(_))) {
            self.lost.add("title format");
        }
        let title = self.line(&[Inline::Text(plain(&title))], Place::Title);
        let colour = self.theme.jira.callouts.get(&kind);
        let colour = colour.map(|Colour(colour)| format!("bgColor={colour}")).unwrap_or_default();
        let title = if title.is_empty() { title } else { format!("title={title}") };
        let options =
            [title.as_str(), colour.as_str()].into_iter().filter(|option| !option.is_empty()).collect::<Vec<_>>();
        let colon = if options.is_empty() { "" } else { ":" };
        self.panel = true;
        self.body(&format!("{{panel{colon}{}}}", options.join("|")), body, "{panel}");
        self.panel = false;
    }

    /// The blocks between the two ends of a macro, which are apart from the list and the quote around.
    fn body(&mut self, open: &str, blocks: Vec<Block>, close: &str) {
        self.next();
        self.text += &format!("{open}\n");
        self.at = At::Start;
        let (marker, marked) = (mem::take(&mut self.marker), mem::take(&mut self.marked));
        self.blocks(blocks);
        self.end_line();
        (self.marker, self.marked) = (marker, marked);
        if !self.text.ends_with('\n') {
            self.text.push('\n');
        }
        self.text += close;
        self.at = At::Block;
    }

    fn code(&mut self, language: Option<String>, mut text: String) {
        let name = language.as_deref().unwrap_or("none").to_lowercase();
        let known = match name.as_str() {
            "sh" | "shell" | "zsh" => "bash",
            "py" => "python",
            "yml" => "yaml",
            "golang" => "go",
            "cs" | "csharp" => "c#",
            "rb" => "ruby",
            "text" | "txt" | "plain" | "plaintext" => "none",
            name => LANGUAGES.iter().find(|known| **known == name).copied().unwrap_or_default(),
        };
        let mut ends = [format!("{{code:{}}}", if known.is_empty() { "none" } else { known }), "{code}".to_owned()];
        let mut shown = known == "none" || !known.is_empty();
        let mut inner = Vec::new();
        // The body has no escapes, and ends at the first end of its macro. With a parameter or in capitals it is none.
        if text.contains("{code}") {
            ends = ["{noformat}".to_owned(), "{noformat}".to_owned()];
            shown = known == "none";
            inner.push("noformat");
        }
        // A macro around looks for its end first, also in here.
        inner.extend((self.quotes > 0).then_some("quote"));
        inner.extend(self.panel.then_some("panel"));
        if let Some(language) = language.filter(|_| !shown) {
            self.lost.add(&format!("code language {language}"));
        }
        for name in inner {
            let end = format!("{{{name}}}");
            if text.contains(&end) {
                self.lost.add(&format!("{end} in code"));
                text = text.replace(&end, &format!("{{{name}\u{200b}}}"));
            }
        }
        self.next();
        self.text += &format!("{}\n{text}\n{}", ends[0], ends[1]);
    }

    fn table(&mut self, header: Option<Vec<Cell>>, rows: Vec<Vec<Cell>>) {
        let header = header.into_iter().map(|row| ("||", row));
        let rows = header.chain(rows.into_iter().map(|row| ("|", row)));
        let rows = rows.map(|(bar, row)| {
            // With a space on both sides no cell can run into the bars.
            let cells = row.iter().map(|cell| match self.line(cell, Place::Cell) {
                cell if cell.is_empty() => format!(" {bar}"),
                cell => format!(" {cell} {bar}"),
            });
            format!("{bar}{}", cells.collect::<String>())
        });
        let rows = rows.collect::<Vec<_>>();
        self.end_line();
        if self.at == At::Table && !self.marker.is_empty() {
            // Without a line between them two tables become one.
            self.text += "\n\\\\";
        }
        self.next();
        self.text += &rows.join("\n");
        self.at = At::Table;
    }

    fn line(&mut self, line: &[Inline], place: Place) -> String {
        let mut pieces = Vec::new();
        self.pieces(line, Within::default(), &mut pieces);
        let blank = |piece: &Piece| {
            matches!(piece.what, What::Char(c) if c.is_ascii_whitespace()) && piece.within == Within::default()
        };
        let end = pieces.iter().rposition(|piece| !blank(piece)).map_or(0, |last| last + 1);
        pieces.truncate(end);
        pieces.drain(..pieces.iter().take_while(|piece| blank(piece)).count());
        join(&pieces, place)
    }

    fn pieces(&mut self, line: &[Inline], within: Within, pieces: &mut Vec<Piece>) {
        let tag = |markup| Piece { what: What::Tag(markup), within };
        for inline in line {
            match inline {
                Inline::Text(text) => pieces.extend(characters(text, within)),
                Inline::Code(text) if text.is_empty() => {}
                Inline::Code(text) => {
                    // A link has a colour of its own.
                    let colour = self.theme.jira.code.as_ref().filter(|_| !within.link);
                    pieces.extend(colour.map(|Colour(colour)| tag(format!("{{color:{colour}}}"))));
                    pieces.push(Piece { what: What::Open(Mark::Code), within });
                    let start = pieces.len();
                    pieces.extend(characters(text, Within { marks: within.marks.with(Mark::Code), ..within }));
                    // Next to a space the marks are text.
                    for i in [start, pieces.len() - 1] {
                        if matches!(pieces[i].what, What::Char(' ')) {
                            pieces[i].what = What::Char('\u{a0}');
                        }
                    }
                    pieces.push(Piece { what: What::Close(Mark::Code), within });
                    pieces.extend(colour.map(|_| tag("{color}".to_owned())));
                }
                // The text of a link cannot have a line break.
                Inline::Break if within.link => pieces.extend(characters(" ", within)),
                Inline::Break => pieces.push(Piece { what: What::Break, within }),
                Inline::Styled(style, line) => self.styled(*style, line, within, pieces),
                Inline::Link { to, title, content } => self.link(to, title, content, within, pieces),
                Inline::Image { from, alt, title, width } => self.image(from, alt, title, *width, within, pieces),
                Inline::Anchor(name) => pieces.push(tag(format!("{{anchor:{}}}", anchor(name)))),
                Inline::Mention(name) if !is_user(name) => {
                    self.users.insert(name.clone());
                    self.lost.add(&format!("mention {name}"));
                    pieces.extend(characters(&format!("[~{name}]"), within));
                }
                Inline::Mention(name) => {
                    self.users.insert(name.clone());
                    pieces.push(Piece { what: What::Mention(format!("[~{name}]")), within });
                }
                Inline::Macro(shown) => {
                    self.lost.add(&format!("macro {}", shown.name));
                    pieces.extend(characters(&shown.to_string(), within));
                }
                Inline::Footnote { number, .. } => {
                    let link = format!("[{number}|#fn{number}]");
                    if within.link {
                        self.lost.add("link in a link");
                    }
                    match (within.link, within.marks.has(Mark::Superscript)) {
                        (true, true) => pieces.extend(characters(&number.to_string(), within)),
                        (true, false) => pieces.push(Piece { what: What::Note(format!("{{^}}{number}{{^}}")), within }),
                        (false, true) => pieces.push(Piece { what: What::Note(link), within }),
                        (false, false) => pieces.push(Piece { what: What::Note(format!("{{^}}{link}{{^}}")), within }),
                    }
                }
            }
        }
    }

    fn styled(&mut self, style: Style, line: &[Inline], within: Within, pieces: &mut Vec<Piece>) {
        let mark = match style {
            Style::Strong => Mark::Strong,
            Style::Emphasis => Mark::Emphasis,
            Style::Deleted => Mark::Deleted,
            Style::Underlined => Mark::Underlined,
            Style::Subscript => Mark::Subscript,
            Style::Superscript => Mark::Superscript,
            Style::Small | Style::Marked => {
                self.lost.add(if style == Style::Small { "<small>" } else { "<mark>" });
                return self.pieces(line, within, pieces);
            }
        };
        if within.marks.has(mark) {
            // A text cannot be bold twice, but it can be smaller twice.
            match style {
                Style::Subscript => self.lost.add("<sub>"),
                Style::Superscript => self.lost.add("<sup>"),
                _ => {}
            }
            return self.pieces(line, within, pieces);
        }
        let mut inner = Vec::new();
        self.pieces(line, Within { marks: within.marks.with(mark), ..within }, &mut inner);
        let after = trim(&mut inner, within, pieces);
        if !inner.is_empty() {
            // `*a**b*` is not two bold texts.
            if matches!(pieces.last(), Some(Piece { what: What::Close(last), .. }) if *last == mark) {
                pieces.pop();
            } else {
                pieces.push(Piece { what: What::Open(mark), within });
            }
            pieces.append(&mut inner);
            pieces.push(Piece { what: What::Close(mark), within });
        }
        pieces.extend(after);
    }

    fn link(&mut self, to: &Target, title: &str, content: &[Inline], within: Within, pieces: &mut Vec<Piece>) {
        let found = match to {
            Target::Url(url) => match unlinkable(url) {
                Some(problem) => Err(problem),
                None => Ok((encode(url), url.as_str())),
            },
            Target::Heading { text, earlier } => match self.headings.links.get(&(text.trim().to_owned(), *earlier)) {
                Some(name) => Ok((format!("#{name}"), text.as_str())),
                None => Err("link to a heading".to_owned()),
            },
            Target::Anchor(name) => Ok((format!("#{}", anchor(name)), name.as_str())),
            Target::Attachment(name) if is_file_name(name) => Ok((format!("^{name}"), name.as_str())),
            // The parser has added the attachment to what is lost.
            Target::Attachment(_) => return self.pieces(content, within, pieces),
        };
        let found = if within.link { Err("link in a link".to_owned()) } else { found };
        let (target, name) = match found {
            Ok(found) => found,
            Err(problem) => {
                self.lost.add(&problem);
                return self.pieces(content, within, pieces);
            }
        };
        let is_url = matches!(to, Target::Url(_));
        let bare = is_url && title.is_empty() && !target.starts_with("mailto:");
        if bare && matches!(content, [Inline::Text(text)] if *text == target) {
            return pieces.push(Piece { what: What::Address(target), within });
        }
        let shown = tooltip(title);
        if shown.trim_end() != title.trim().replace(['\n', '\t'], " ") {
            self.lost.add("link title");
        }
        let mut inner = Vec::new();
        self.pieces(content, Within { link: true, ..within }, &mut inner);
        let after = trim(&mut inner, within, pieces);
        if inner.iter().all(|piece| matches!(piece.what, What::Tag(_) | What::Open(_) | What::Close(_))) {
            inner.extend(characters(name, Within { link: true, ..within }));
        }
        pieces.push(Piece { what: What::Link, within });
        pieces.append(&mut inner);
        pieces.push(Piece { what: What::To { target, title: shown, is_url }, within });
        pieces.extend(after);
    }

    fn image(
        &mut self,
        from: &Source,
        alt: &str,
        title: &str,
        width: Option<u32>,
        within: Within,
        pieces: &mut Vec<Piece>,
    ) {
        let label = |name: &str| [Inline::Text(if alt.trim().is_empty() { name } else { alt }.to_owned())];
        // The server shows an error for a file of another type.
        let target = match from {
            Source::Url(url) if is_image(url) => encode(url),
            Source::Url(url) => {
                self.lost.add("image");
                return self.link(&Target::Url(url.clone()), title, &label(url), within, pieces);
            }
            Source::Attachment(name) if is_image(name) && is_file_name(name) => {
                self.attachments.insert(name.clone());
                name.clone()
            }
            Source::Attachment(name) => {
                return self.link(&Target::Attachment(name.clone()), title, &label(name), within, pieces);
            }
        };
        let width = width.map(|width| width.to_string()).unwrap_or_default();
        let options = [("width", width), ("alt", option(alt)), ("title", option(title))];
        let options =
            options.iter().filter(|(_, value)| !value.is_empty()).map(|(name, value)| format!("{name}={value}"));
        let options = options.collect::<Vec<_>>().join(",");
        let bar = if options.is_empty() { "" } else { "|" };
        pieces.push(Piece { what: What::Image(format!("!{target}{bar}{options}!")), within });
    }
}

/// How links find the headings. A key is what a heading says, and how many earlier ones say the same.
#[derive(Default)]
struct Headings {
    /// The name that a link to the heading needs.
    links: HashMap<(String, usize), String>,
    /// The anchors to write, by the number of the heading.
    anchors: HashMap<usize, String>,
}

impl Headings {
    fn of(blocks: &[Block]) -> Self {
        let mut all = Vec::new();
        lines(blocks, &mut all);
        let mut wanted = HashSet::new();
        for (_, line) in &all {
            heading_links(line, &mut wanted);
        }
        let mut headings = Self::default();
        let mut earlier = HashMap::new();
        let mut names = HashSet::new();
        for (i, (_, line)) in all.iter().filter(|(heading, _)| *heading).enumerate() {
            let text = plain(line).trim().to_owned();
            let count: &mut usize = earlier.entry(text.clone()).or_default();
            let key = (text, *count);
            *count += 1;
            let name = heading_name(&key.0);
            // Of several headings with one name, a link finds the first.
            let free = names.insert(name.clone());
            if !wanted.contains(&(key.0.as_str(), key.1)) {
                continue;
            }
            let simple = line.iter().all(|inline| matches!(inline, Inline::Text(_)));
            // The server makes the name from the markup, so it is known only where that is the text itself.
            let simple = simple && Writer::new(&Theme::default()).line(line, Place::Inside) == key.0;
            if free && simple && !name.is_empty() {
                headings.links.insert(key, name);
            } else {
                let name = format!("Zheading{}", i + 1);
                headings.links.insert(key, name.clone());
                headings.anchors.insert(i, name);
            }
        }
        headings
    }
}

fn heading_links<'b>(line: &'b [Inline], found: &mut HashSet<(&'b str, usize)>) {
    for inline in line {
        match inline {
            Inline::Styled(_, line) => heading_links(line, found),
            Inline::Link { to, content, .. } => {
                if let Target::Heading { text, earlier } = to {
                    found.insert((text.trim(), *earlier));
                }
                heading_links(content, found);
            }
            _ => {}
        }
    }
}

/// The name that the server gives a heading. Empty if it takes more than single characters out.
fn heading_name(text: &str) -> String {
    let bytes = text.as_bytes();
    let block = |w: &[u8]| w == b"bq." || w[0] == b'h' && w[1].is_ascii_digit() && w[2] == b'.';
    if bytes.windows(3).any(block) || text.contains(|c: char| c.is_whitespace() && c != ' ') {
        return String::new();
    }
    let mut name = String::new();
    for byte in bytes {
        match byte {
            b' ' | b'[' | b']' | b'*' | b'_' | b'^' | b'-' | b'~' | b'+' | b'|' => {}
            b'.' => name.push('.'),
            byte if byte.is_ascii_alphanumeric() => name.push(char::from(*byte)),
            byte => name += &format!("%{byte:02X}"),
        }
    }
    name
}

/// The server takes marks out of the name of an anchor, but not of a link to it, so both have only letters and
/// digits here. No name of a footnote and no `Zheading1` comes out.
fn anchor(name: &str) -> String {
    let mut text = String::new();
    for (i, c) in name.char_indices() {
        if c.is_ascii_alphanumeric() && c != 'Z' && !(i == 0 && name.starts_with("fn")) {
            text.push(c);
        } else {
            text += &format!("Z{:x}Z", u32::from(c));
        }
    }
    text
}

/// A name has no escapes.
fn is_file_name(name: &str) -> bool {
    let entity = name.match_indices('&').any(|(i, _)| is_entity(name[i + 1..].chars()));
    !name.is_empty() && !entity && !name.contains(|c: char| !is_common(c) || "|![]{}#^\\\"<>".contains(c))
}

/// The server guesses the type of a file from its name, and shows only images and what it does not know.
fn is_image(name: &str) -> bool {
    let path = name.split('?').next().unwrap_or_default();
    let file = path.rsplit('/').next().unwrap_or_default();
    file.rsplit_once('.').is_none_or(|(_, kind)| {
        let kind = kind.to_ascii_lowercase();
        // `build-1.2`, `python-3.10-blue`
        kind.chars().all(|c| c.is_ascii_digit())
            || kind.contains(|c: char| !c.is_ascii_alphanumeric())
            || IMAGES.contains(&kind.as_str())
            || ["asp", "aspx", "cgi", "jsp", "php"].contains(&kind.as_str())
    })
}

/// The server shows an error for `http:a`.
fn unlinkable(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    (!matches!(scheme.as_str(), "mailto" | "file") && !rest.starts_with("//")).then(|| format!("link {scheme}:"))
}

fn encode(url: &str) -> String {
    let mut text = String::new();
    for (i, c) in url.char_indices() {
        match c {
            '[' | ']' | '|' | '{' | '}' | '\\' | '^' | '!' | '"' | '<' | '>' | '`' => {
                text += &format!("%{:02X}", u32::from(c));
            }
            '&' if is_entity(url[i + 1..].chars()) => text += "&amp;",
            c if is_common(c) => text.push(c),
            c => {
                for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                    text += &format!("%{byte:02X}");
                }
            }
        }
    }
    text
}

/// The title of a link, which has no escapes: a backslash is text in it, and some marks have to go.
fn tooltip(title: &str) -> String {
    let mut text = String::new();
    let mut before = Side::Blank;
    let mut rest = title.trim().chars().peekable();
    while let Some(c) = rest.next() {
        let blank = rest.peek().is_some_and(char::is_ascii_whitespace);
        match c {
            '\n' | '\t' => text.push(' '),
            '[' | '{' => text.push('('),
            ']' | '}' => text.push(')'),
            // It would begin an image.
            '!' if !before.is_letter() && !blank => {}
            c => text.push(c),
        }
        before = Side::Char(c);
    }
    // The server takes the space away. Without it an address in the title goes on behind the link, and `\]` does not
    // end the link.
    let open = text.contains(':') || text.ends_with('\\');
    text + if open { " " } else { "" }
}

/// The value of an option of an image, where a backslash is text.
fn option(value: &str) -> String {
    let mut text = String::new();
    for (i, c) in value.trim().char_indices() {
        let (before, after) = value.trim().split_at(i);
        match c {
            '\n' | '\t' => text.push(' '),
            ',' | '!' | '"' | '|' | '{' | '}' | '[' | ']' | '\\' => text += &entity(c),
            '&' if is_entity(after[1..].chars()) => text += &entity(c),
            ':' if is_scheme(before.chars().rev(), after[1..].chars()) => text += &entity(c),
            c if is_common(c) => text.push(c),
            c => text += &entity(c),
        }
    }
    text
}

fn entity(c: char) -> String {
    if c == '&' { "&amp;".to_owned() } else { format!("&#{};", u32::from(c)) }
}

/// Whether a `&` before this makes an entity.
fn is_entity(mut after: impl Iterator<Item = char>) -> bool {
    after.next().is_some_and(|c| c == '#' || c.is_ascii_alphanumeric())
        && after.find(|c| !c.is_ascii_alphanumeric()) == Some(';')
}

/// Whether a `:` between these makes a link.
fn is_scheme(before: impl Iterator<Item = char>, mut after: impl Iterator<Item = char>) -> bool {
    let word: String = before.take(6).take_while(char::is_ascii_alphabetic).map(|c| c.to_ascii_lowercase()).collect();
    let ends = |scheme: &str| scheme.len() <= word.len() && scheme.bytes().rev().eq(word.bytes().take(scheme.len()));
    if ["mailto", "file"].into_iter().any(ends) {
        return after.next().is_none_or(|c| !c.is_ascii_whitespace());
    }
    ["http", "https", "ftp", "irc", "news", "nntp"].into_iter().any(ends) && after.take(2).eq("//".chars())
}

/// A part of a line.
struct Piece {
    what: What,
    within: Within,
}

enum What {
    Char(char),
    Open(Mark),
    Close(Mark),
    Break,
    /// Begins a link, whose text follows.
    Link,
    /// Ends a link.
    To {
        target: String,
        title: String,
        is_url: bool,
    },
    /// A link that shows its own address.
    Address(String),
    Image(String),
    Mention(String),
    Note(String),
    /// That of a macro.
    Tag(String),
}

/// A format, or code, which has a mark at each end.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Strong,
    Emphasis,
    Deleted,
    Underlined,
    Superscript,
    Subscript,
    Code,
}

impl Mark {
    const ALL: [Self; 7] =
        [Self::Strong, Self::Emphasis, Self::Deleted, Self::Underlined, Self::Superscript, Self::Subscript, Self::Code];

    /// Code has two of it.
    fn sign(self) -> char {
        match self {
            Self::Strong => '*',
            Self::Emphasis => '_',
            Self::Deleted => '-',
            Self::Underlined => '+',
            Self::Superscript => '^',
            Self::Subscript => '~',
            Self::Code => '{',
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Marks(u8);

impl Marks {
    fn has(self, mark: Mark) -> bool {
        self.0 & (1 << mark as u8) != 0
    }

    fn has_sign(self, sign: char) -> bool {
        Mark::ALL.into_iter().any(|mark| mark.sign() == sign && self.has(mark))
    }

    fn with(self, mark: Mark) -> Self {
        Self(self.0 | (1 << mark as u8))
    }
}

/// What is around a part of a line.
#[derive(Clone, Copy, Default, PartialEq)]
struct Within {
    marks: Marks,
    /// The text of a link.
    link: bool,
}

fn characters(text: &str, within: Within) -> impl Iterator<Item = Piece> {
    text.chars().map(move |c| Piece { what: What::Char(if matches!(c, '\n' | '\t') { ' ' } else { c }), within })
}

/// Moves the space at the start of a text that gets marks to before it, and returns the space at its end: next to
/// white space the marks are text.
fn trim(inner: &mut Vec<Piece>, within: Within, pieces: &mut Vec<Piece>) -> Vec<Piece> {
    let blank = |piece: &Piece| match piece.what {
        What::Char(c) => c.is_ascii_whitespace() && !piece.within.marks.has(Mark::Code),
        What::Break => true,
        _ => false,
    };
    let end = inner.iter().rposition(|piece| !blank(piece)).map_or(0, |last| last + 1);
    let after = inner.split_off(end).into_iter().map(|piece| Piece { within, ..piece }).collect();
    let start = inner.iter().take_while(|piece| blank(piece)).count();
    pieces.extend(inner.drain(..start).map(|piece| Piece { within, ..piece }));
    after
}

/// What is next to a character.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    /// White space, or an end of the line.
    Blank,
    Markup,
    Char(char),
}

impl Side {
    /// The server asks for the Unicode classes L and Nd. This says yes only where that is sure, and a wrong no costs a
    /// needless backslash.
    fn is_letter(self) -> bool {
        let Self::Char(c) = self else { return false };
        c.is_ascii_alphanumeric()
            || c.is_alphabetic()
                && matches!(c, 'À'..='ʯ' | 'Ͱ'..='ԯ' | 'ᄀ'..='ᇿ' | 'ぁ'..='ㆎ' | '㐀'..='龥' | '가'..='힣')
    }

    /// Says yes to all of L and Nd and some more.
    fn may_be_letter(self) -> bool {
        matches!(self, Self::Char(c) if c.is_alphanumeric())
    }
}

/// The side of what is at `i`, which can be outside the line.
fn side(pieces: &[Piece], i: usize) -> Side {
    match pieces.get(i).map(|piece| &piece.what) {
        None | Some(What::Break) => Side::Blank,
        Some(What::Char(c)) if c.is_ascii_whitespace() => Side::Blank,
        Some(What::Char(c)) => Side::Char(*c),
        Some(_) => Side::Markup,
    }
}

/// The character that the text can have at `i`, be it text or a mark.
fn symbol(pieces: &[Piece], i: usize) -> Option<char> {
    match pieces.get(i)?.what {
        What::Char(c) => Some(c),
        What::Open(mark) | What::Close(mark) => Some(mark.sign()),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Escape {
    No,
    Backslash,
    Entity,
}

/// What follows the `(` of an icon.
const ICONS: &[&str] = &[
    "y)", "n)", "i)", "/)", "x)", "!)", "+)", "-)", "?)", "on)", "off)", "*)", "*r)", "*g)", "*b)", "*y)", "flag)",
    "flagoff)",
];

fn escapes(pieces: &[Piece], place: Place) -> Vec<Escape> {
    use Escape::{Backslash, Entity, No};
    let mut escapes = vec![No; pieces.len()];
    let mut bracket = false;
    for i in (0..pieces.len()).rev() {
        let What::Char(c) = pieces[i].what else {
            bracket |= matches!(pieces[i].what, What::To { .. } | What::Address(_) | What::Mention(_) | What::Note(_));
            continue;
        };
        let within = pieces[i].within;
        let before = side(pieces, i.wrapping_sub(1));
        let after = side(pieces, i + 1);
        let has = |text: &str| text.chars().enumerate().all(|(k, c)| symbol(pieces, i + 1 + k) == Some(c));
        let text = |i: usize| match pieces.get(i)?.what {
            What::Char(c) => Some(c),
            _ => None,
        };
        let link = |i: usize| matches!(pieces.get(i).map(|piece| &piece.what), Some(What::Link | What::To { .. }));
        let tag = |i: usize| matches!(pieces.get(i).map(|piece| &piece.what), Some(What::Tag(_)));
        escapes[i] = match c {
            '\\' if place == Place::Title => Entity,
            // Before a mark the backslash goes away, and two of them break the line.
            '\\' if after != Side::Blank && !after.is_letter() => Entity,
            '{' | '}' if within.marks.has(Mark::Code) || place == Place::Title => Entity,
            '[' | ']' | '!' | '|' if within.link => Entity,
            // `\{\{` still begins inline code.
            '{' if after == Side::Char('{') => Entity,
            '{' if after != Side::Char('}') => Backslash,
            // A link and an image go over the borders of cells.
            '[' if (bracket || place == Place::Cell) && after != Side::Char(']') => Backslash,
            '|' if place == Place::Title => Entity,
            '|' if place == Place::Cell => Backslash,
            '&' if is_entity((i + 1..).map_while(text)) => Entity,
            ':' if is_scheme((0..i).rev().map_while(text), (i + 1..).map_while(text)) => Entity,
            ':' if matches!(after, Side::Char('D' | 'P' | 'p')) && !side(pieces, i + 2).is_letter() => Entity,
            '(' if ICONS.iter().any(|icon| has(icon) && !side(pieces, i + 1 + icon.len()).is_letter()) => Backslash,
            '(' | ')' if !after.is_letter() && is_face(pieces, i) => Backslash,
            // `--` and `---` between spaces become a dash. The text of a link is a line of its own for that.
            '-' if before == Side::Blank || link(i.wrapping_sub(1)) => {
                let dashes = (i..i + 4).take_while(|i| text(*i) == Some('-')).count();
                let end = i + dashes;
                let alone = matches!(dashes, 2 | 3) && (side(pieces, end) == Side::Blank || link(end));
                if alone { Backslash } else { No }
            }
            // `${anchor:a}` and `{anchor:a}}` are text.
            '$' if tag(i + 1) => Entity,
            '}' if tag(i.wrapping_sub(1)) => Entity,
            c if within.marks != Marks::default() && !is_common(c) => Entity,
            _ => No,
        };
        bracket |= c == ']';
    }
    if let Some((i, escape)) = line_start(pieces, place)
        && matches!(pieces[i].what, What::Char(_))
    {
        escapes[i] = escape;
    }
    pairs(pieces, place, &mut escapes);
    escapes
}

/// Whether a format or an image can contain the character as it is. The server allows only the Unicode classes L, Nd,
/// Z, S, M and P in it, so `*a①*` is text, and so is an emoji that is newer than its Java.
fn is_common(c: char) -> bool {
    let sign = c.is_control()
        || !c.is_ascii() && c.is_numeric()
        || matches!(c, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{180e}')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
        || matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{feff}' | '\u{fff0}'..='\u{fffb}');
    !sign && (c <= '\u{ffff}' || matches!(c, '🌀'..='🙏' | '🚀'..='🛅'))
}

/// Whether the bracket at `i` ends a face like `:)`.
fn is_face(pieces: &[Piece], i: usize) -> bool {
    let before = |k: usize| i.checked_sub(k).and_then(|i| symbol(pieces, i));
    let eyes = |c| matches!(c, Some(':' | ';'));
    eyes(before(1)) || before(1) == Some('-') && eyes(before(2))
}

/// The place of what would make another block of the line.
fn line_start(pieces: &[Piece], place: Place) -> Option<(usize, Escape)> {
    if matches!(place, Place::Inside | Place::Title) {
        return None;
    }
    let is = |i, c| symbol(pieces, i) == Some(c);
    let level = is(0, 'h') && matches!(symbol(pieces, 1), Some('1'..='6')) || is(0, 'b') && is(1, 'q');
    if level && is(2, '.') {
        return Some((2, Escape::Entity));
    }
    let marks = (0..pieces.len()).take_while(|i| matches!(symbol(pieces, *i), Some('*' | '#' | '-'))).count();
    let rule = matches!(marks, 4 | 5) && marks == pieces.len();
    let list = place != Place::Item && marks > 0 && side(pieces, marks) == Side::Blank;
    (is(0, '|') || rule || list).then_some((0, Escape::Backslash))
}

/// Escapes the marks of formats, which count in pairs: one after which no letter ends a format that one before which
/// no letter began.
fn pairs(pieces: &[Piece], place: Place, escapes: &mut [Escape]) {
    const PAIRED: &str = "*_-+^~!?";
    // What this file writes with a mark makes a pair with the same character in the text.
    let used = pieces.iter().fold(Marks::default(), |used, piece| match &piece.what {
        What::Open(mark) => used.with(*mark),
        What::Note(_) => used.with(Mark::Superscript),
        _ => used,
    });
    // The title of a link has no escapes, so a `!` in it can end an image too.
    let images = pieces.iter().any(|piece| match &piece.what {
        What::Image(_) => true,
        What::To { title, .. } => title.contains('!'),
        _ => false,
    });
    let mut ends = [false; PAIRED.len()];
    for i in (0..pieces.len()).rev() {
        let What::Char(c) = pieces[i].what else { continue };
        let Some(end) = PAIRED.find(c).and_then(|k| ends.get_mut(k)) else { continue };
        let bare = |i: usize| symbol(pieces, i) == Some(c) && escapes.get(i) == Some(&Escape::No);
        if c == '?' && !bare(i + 1) {
            continue;
        }
        let next = if c == '?' { i + 2 } else { i + 1 };
        let (before, after) = (side(pieces, i.wrapping_sub(1)), side(pieces, next));
        let border = before == Side::Markup || after == Side::Markup;
        // The text of a format cannot begin with its mark.
        let opens = border || !before.is_letter() && after != Side::Blank && !bare(next);
        let closes = border || before != Side::Blank && !after.is_letter();
        let within = pieces[i].within;
        let hit = if used.has_sign(c) || c == '!' && images {
            opens || closes || within.marks.has_sign(c)
        } else {
            opens && (*end || within.marks.has(Mark::Code) || place == Place::Cell && c == '!')
        };
        *end |= closes;
        if hit && escapes[i] == Escape::No {
            escapes[i] = Escape::Backslash;
        }
    }
}

/// Whether each mark needs braces: next to a letter `*a*` is text, and `{*}a{*}` is not.
fn braces(pieces: &[Piece], place: Place) -> Vec<bool> {
    let mut ends = vec![0; pieces.len()];
    let mut open = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        match piece.what {
            What::Open(_) => open.push(i),
            What::Close(_) => ends[open.pop().unwrap_or(i)] = i,
            _ => {}
        }
    }
    let list = line_start(pieces, place).is_some();
    let mut braces = vec![false; pieces.len()];
    for (i, piece) in pieces.iter().enumerate() {
        let What::Open(mark) = piece.what else { continue };
        let end = ends[i];
        let around = i > 0 && matches!(pieces[i - 1].what, What::Open(_)) && braces[i - 1]
            || pieces.get(end + 1).is_some_and(|piece| matches!(piece.what, What::Close(_))) && braces[end + 1];
        // `{*}` would be a mark with the braces of the text.
        let braced =
            |i: usize| side(pieces, i.wrapping_sub(1)) == Side::Char('{') && side(pieces, i + 1) == Side::Char('}');
        let tight = side(pieces, i.wrapping_sub(1)).may_be_letter()
            || side(pieces, end + 1).may_be_letter()
            || mark != Mark::Code && (around || braced(i) || braced(end))
            || i == 0 && list;
        (braces[i], braces[end]) = (tight, tight);
    }
    braces
}

/// Whether the address of a link that ends before `i` seems to go on to the next link, which the server then leaves
/// as text. Behind an image that follows directly, not even a space ends it.
fn runs_on(pieces: &[Piece], i: usize, place: Place) -> bool {
    let mut image = false;
    for piece in &pieces[i..] {
        match &piece.what {
            What::Link | What::Address(_) | What::Mention(_) => return true,
            What::Note(markup) if markup.starts_with('[') || image && markup.contains('[') => return true,
            What::Image(_) => image = true,
            _ if image => {}
            // The server takes a coloured text out before it looks for links.
            What::Char(_) if piece.within.marks.has(Mark::Code) => {}
            What::Char(c) if c.is_ascii_whitespace() || !c.is_ascii() && *c != '\u{a0}' && is_common(*c) => {
                return false;
            }
            What::Break | What::Note(_) => return false,
            _ => {}
        }
    }
    // The next link can be in the next cell.
    image && place == Place::Cell
}

fn join(pieces: &[Piece], place: Place) -> String {
    let escapes = escapes(pieces, place);
    let braces = braces(pieces, place);
    let mut text = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        let (before, after) = (i.wrapping_sub(1), i + 1);
        match &piece.what {
            What::Char('\u{a0}') => text += "&nbsp;",
            What::Char(c) => match escapes[i] {
                Escape::No => text.push(*c),
                Escape::Backslash if place != Place::Title => text.extend(['\\', *c]),
                _ => text += &entity(*c),
            },
            What::Open(Mark::Code) => text += if braces[i] { "{{{}" } else { "{{" },
            What::Close(Mark::Code) => text += if braces[i] { "{}}}" } else { "}}" },
            What::Open(mark) | What::Close(mark) if braces[i] => text += &format!("{{{}}}", mark.sign()),
            What::Open(mark) | What::Close(mark) => text.push(mark.sign()),
            What::Break => {
                text.truncate(text.trim_end_matches(' ').len());
                // Without the space behind it, a later backslash can keep the line from breaking.
                text += if text.is_empty() { "\\\\" } else { " \\\\" };
                text += if after < pieces.len() { " " } else { "" };
            }
            What::Link => text.push('['),
            What::To { target, title, is_url } => {
                text += &format!("|{target}");
                if !title.is_empty() || *is_url && runs_on(pieces, after, place) {
                    text += &format!("|{title}");
                }
                text.push(']');
            }
            What::Address(url) if runs_on(pieces, after, place) => {
                let label = characters(url, Within { link: true, ..Within::default() }).collect::<Vec<_>>();
                text += &format!("[{}|{url}|]", join(&label, Place::Title));
            }
            What::Address(url) => text += &format!("[{url}]"),
            What::Image(image) => {
                // Next to a letter it is text.
                text += if side(pieces, before).may_be_letter() { "&#8203;" } else { "" };
                text += image;
                text += if side(pieces, after).may_be_letter() { "&#8203;" } else { "" };
            }
            What::Mention(markup) | What::Note(markup) | What::Tag(markup) => text += markup,
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::UNSTYLED;

    fn check(blocks: Vec<Block>, wiki: &str, lost: &str) {
        let got = write(blocks, Lost::default(), Vec::new(), &UNSTYLED);
        assert_eq!((got.text.as_str(), got.lost.to_string().as_str()), (wiki, lost));
    }

    fn check_line(line: Vec<Inline>, wiki: &str, lost: &str) {
        check(vec![Block::Paragraph(line)], wiki, lost);
    }

    fn text(text: &str) -> Inline {
        Inline::Text(text.to_owned())
    }

    fn paragraph(line: &str) -> Block {
        Block::Paragraph(vec![text(line)])
    }

    fn code(text: &str) -> Block {
        Block::Code { language: None, text: text.to_owned() }
    }

    fn callout(kind: Kind, title: &str, body: Vec<Block>) -> Block {
        let title = if title.is_empty() { Vec::new() } else { vec![text(title)] };
        Block::Callout { kind, title, body }
    }

    fn link(to: Target, content: &str) -> Inline {
        Inline::Link { to, title: String::new(), content: vec![text(content)] }
    }

    fn web(url: &str) -> Target {
        Target::Url(url.to_owned())
    }

    fn image(from: Source, alt: &str, title: &str, width: Option<u32>) -> Inline {
        Inline::Image { from, alt: alt.to_owned(), title: title.to_owned(), width }
    }

    fn picture(alt: &str) -> Inline {
        image(Source::Url("https://example.com/a.png".to_owned()), alt, "", None)
    }

    fn attached(name: &str) -> Source {
        Source::Attachment(name.to_owned())
    }

    fn note(number: usize) -> Inline {
        Inline::Footnote { number, first: true }
    }

    #[test]
    fn a_callout_is_a_panel() {
        for (kind, start, lost) in [
            (Kind::Note, "{panel:title=참고|bgColor=#deebff}", ""),
            (Kind::Tip, "{panel:title=참고|bgColor=#e3fcef}", ""),
            (Kind::Important, "{panel:title=참고|bgColor=#eae6ff}", ""),
            (Kind::Warning, "{panel:title=참고|bgColor=#fffae6}", ""),
            (Kind::Caution, "{panel:title=참고|bgColor=#ffebe6}", ""),
            (Kind::Panel, "{panel:title=참고}", ""),
            (Kind::Expand, "{panel:title=참고}", "<details>"),
        ] {
            check(vec![callout(kind, "참고", vec![paragraph("본문")])], &format!("{start}\n본문\n{{panel}}"), lost);
        }
        check(vec![callout(Kind::Panel, "", Vec::new())], "{panel}\n{panel}", "");
    }

    #[test]
    fn the_title_of_a_panel_is_text() {
        let title = vec![text("a|b {c} (x) \\ "), Inline::Code("d".to_owned())];
        check(
            vec![Block::Callout { kind: Kind::Panel, title, body: vec![paragraph("본문")] }],
            "{panel:title=a&#124;b &#123;c&#125; &#40;x) &#92; d}\n본문\n{panel}",
            "title format",
        );
    }

    #[test]
    fn a_callout_has_blocks() {
        let list = Block::List { ordered: false, items: vec![vec![Block::Plain(vec![text("a")])]] };
        check(
            vec![callout(Kind::Tip, "", vec![list, code("x"), Block::Quote(vec![paragraph("인용")])])],
            "{panel:bgColor=#e3fcef}\n* a\n\n{code:none}\nx\n{code}\n\n{quote}\n인용\n{quote}\n{panel}",
            "",
        );
        check(
            vec![Block::Quote(vec![callout(Kind::Panel, "", vec![paragraph("본문")]), paragraph("뒤")])],
            "{quote}\n{panel}\n본문\n{panel}\n\n뒤\n{quote}",
            "",
        );
    }

    #[test]
    fn a_callout_in_a_callout_is_a_quote() {
        check(
            vec![callout(Kind::Note, "바깥", vec![callout(Kind::Tip, "안", vec![paragraph("본문")])])],
            "{panel:title=바깥|bgColor=#deebff}\n{quote}\n*안*\n\n본문\n{quote}\n{panel}",
            "nested panel",
        );
    }

    #[test]
    fn code_does_not_end_the_macro_around() {
        check(
            vec![Block::Quote(vec![code("{quote} {QUOTE}")]), callout(Kind::Panel, "", vec![code("{panel} {quote}")])],
            "{quote}\n{code:none}\n{quote\u{200b}} {QUOTE}\n{code}\n{quote}\n\n\
             {panel}\n{code:none}\n{panel\u{200b}} {quote}\n{code}\n{panel}",
            "{panel} in code, {quote} in code",
        );
    }

    #[test]
    fn a_footnote_links_to_its_note() {
        let notes = vec![vec![paragraph("각주"), paragraph("둘째")], vec![code("x")]];
        check(
            vec![Block::Paragraph(vec![text("본문"), note(1), text("은 "), note(2)]), Block::Footnotes(notes)],
            "본문{^}[1|#fn1]{^}은 {^}[2|#fn2]{^}\n\n----\n# {anchor:fn1}각주 \\\\ \\\\ 둘째\n\
             # {anchor:fn2}\n{code:none}\nx\n{code}",
            "",
        );
        check_line(vec![Inline::Styled(Style::Superscript, vec![text("가"), note(3)])], "^가[3|#fn3]^", "");
    }

    #[test]
    fn an_image_has_options() {
        let source = || Source::Url("https://example.com/a.png".to_owned());
        check_line(vec![image(source(), "설명", "제목", None)], "!https://example.com/a.png|alt=설명,title=제목!", "");
        check_line(vec![picture("")], "!https://example.com/a.png!", "");
        check_line(
            vec![picture("a, b! {c}\n|d\\")],
            "!https://example.com/a.png|alt=a&#44; b&#33; &#123;c&#125; &#124;d&#92;!",
            "",
        );
        check_line(
            vec![text("앞"), picture("x"), text("를")],
            "앞&#8203;!https://example.com/a.png|alt=x!&#8203;를",
            "",
        );
        check_line(
            vec![Inline::Link { to: web("https://example.com/b"), title: String::new(), content: vec![picture("x")] }],
            "[!https://example.com/a.png|alt=x!|https://example.com/b]",
            "",
        );
    }

    #[test]
    fn an_image_has_a_width() {
        let svg = "구조-0123456789abcdef.svg";
        check_line(vec![image(attached(svg), "", "", Some(300))], &format!("!{svg}|width=300!"), "");
        check_line(vec![image(attached(svg), "구조", "", Some(300))], &format!("!{svg}|width=300,alt=구조!"), "");
        let source = Source::Url("https://example.com/a.png".to_owned());
        check_line(vec![image(source, "", "제목", Some(20))], "!https://example.com/a.png|width=20,title=제목!", "");
    }

    #[test]
    fn an_attachment_has_a_safe_name() {
        check_line(vec![link(Target::Attachment("보고서 1.pdf".to_owned()), "글")], "[글|^보고서 1.pdf]", "");
        check_line(vec![image(attached("보고서.pdf"), "", "", None)], "[보고서.pdf|^보고서.pdf]", "");
        for name in
            ["a|b.png", "a!b.png", "a]b.png", "a}b.png", "a{b.png", "a#b.png", "a^b.png", "a&amp;b.png", "a\nb.png"]
        {
            check_line(vec![link(Target::Attachment(name.to_owned()), "글")], "글", "");
            check_line(vec![image(attached(name), "그림", "", None)], "그림", "");
        }
    }

    #[test]
    fn an_image_of_another_type_is_a_link() {
        let from = Source::Url("https://example.com/a.pdf".to_owned());
        check_line(vec![image(from, "그림", "", None)], "[그림|https://example.com/a.pdf]", "image");
    }

    #[test]
    fn an_anchor_has_letters_and_digits() {
        check_line(
            vec![Inline::Anchor("a}b-1".to_owned()), link(Target::Anchor("a}b-1".to_owned()), "글")],
            "{anchor:aZ7dZbZ2dZ1}[글|#aZ7dZbZ2dZ1]",
            "",
        );
        check_line(vec![Inline::Anchor("fn1".to_owned())], "{anchor:Z66Zn1}", "");
    }

    #[test]
    fn a_link_finds_its_heading() {
        let to = |text: &str, earlier| Target::Heading { text: text.to_owned(), earlier };
        check(
            vec![
                Block::Heading(2, vec![text("Getting Started (v2)")]),
                Block::Heading(1, vec![text("같은 것")]),
                Block::Heading(1, vec![text("같은 것")]),
                Block::Heading(1, vec![Inline::Code("코드".to_owned())]),
                Block::Paragraph(vec![
                    link(to("Getting Started (v2)", 0), "가"),
                    text(" "),
                    link(to("같은 것", 0), "나"),
                    text(" "),
                    link(to("같은 것", 1), "다"),
                    text(" "),
                    link(to("코드", 0), "라"),
                    text(" "),
                    link(to("없는 것", 0), "마"),
                ]),
            ],
            "h2. Getting Started (v2)\n\nh1. 같은 것\n\nh1. {anchor:Zheading3}같은 것\n\n\
             h1. {anchor:Zheading4}{{코드}}\n\n\
             [가|#GettingStarted%28v2%29] [나|#%EA%B0%99%EC%9D%80%EA%B2%83] [다|#Zheading3] [라|#Zheading4] 마",
            "link to a heading",
        );
    }

    #[test]
    fn links_side_by_side_stay_apart() {
        let links = || vec![link(web("https://a.b"), "a"), text(","), link(web("https://a.b"), "b")];
        check_line(links(), "[a|https://a.b|],[b|https://a.b]", "");
        let mut line = links();
        line.insert(1, picture(""));
        line.insert(2, text(" 그리고 "));
        check_line(line, "[a|https://a.b|]!https://example.com/a.png! 그리고 ,[b|https://a.b]", "");
    }

    /// The server reads an entity in an address too.
    #[test]
    fn an_address_keeps_what_looks_like_an_entity() {
        check_line(vec![link(web("https://a.b/?c=1&amp;d=2"), "글")], "[글|https://a.b/?c=1&amp;amp;d=2]", "");
    }

    /// The server shows an error for such an address, and an image in place of such a title.
    #[test]
    fn a_link_has_only_what_the_server_takes() {
        check_line(vec![link(web("http:/a.b"), "글")], "글", "link http:");
        let title = "a !b c".to_owned();
        let link = Inline::Link { to: web("https://a.b"), title, content: vec![text("글")] };
        check_line(vec![link], "[글|https://a.b|a b c]", "link title");
    }

    #[test]
    fn a_format_has_marks() {
        let styled = |style, line: &str| Inline::Styled(style, vec![text(line)]);
        check_line(
            vec![
                text("H"),
                styled(Style::Subscript, "2"),
                text("O x"),
                styled(Style::Superscript, "2"),
                text(" "),
                styled(Style::Underlined, "밑줄"),
                text(" "),
                styled(Style::Small, "작게"),
            ],
            "H{~}2{~}O x{^}2{^} +밑줄+ 작게",
            "<small>",
        );
        check_line(vec![styled(Style::Strong, "a①\u{200d}")], "*a&#9312;&#8205;*", "");
        check_line(
            vec![Inline::Styled(Style::Superscript, vec![text("a"), styled(Style::Superscript, "b")])],
            "^ab^",
            "<sup>",
        );
    }
}
