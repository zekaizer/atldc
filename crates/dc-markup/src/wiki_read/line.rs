//! Reads what a line says, once its macros are out.
//!
//! The server applies one regular expression after another to it.

use std::collections::HashMap;
use std::mem::take;

use super::{Mark, Part, Piece, Reader, char_of, is_empty, split, trim};
use crate::markdown::one_line;
use crate::model::{Inline, Source, Style, Target, is_user, pixels, plain};
use crate::parse::decode;
use crate::wiki::IMAGES;

impl Reader<'_> {
    /// Reads what a line says. It has no line break in it.
    pub fn line(&mut self, pieces: Vec<Piece>) -> Vec<Part> {
        let pieces = self.images(pieces);
        let pieces = escapes(self.links(pieces));
        let mut pieces = dashes(self.icons(pieces));
        for (open, close, mark) in MARKS {
            pieces = pairs(pieces, open, close, *mark);
        }
        build(pieces)
    }

    pub fn images(&mut self, pieces: Vec<Piece>) -> Vec<Piece> {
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

    pub fn links(&mut self, pieces: Vec<Piece>) -> Vec<Piece> {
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

/// Whether this shows nothing.
fn has_only_anchors(inline: &Inline) -> bool {
    match inline {
        Inline::Anchor(_) | Inline::Break => true,
        Inline::Styled(_, line) => line.iter().all(has_only_anchors),
        _ => is_empty(inline),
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

/// Whether the text, which is ASCII, stands at `i` and can be markup.
fn has(pieces: &[Piece], i: usize, text: &str) -> bool {
    text.chars().enumerate().all(|(k, c)| pieces.get(i + k).and_then(char_of) == Some(c))
}

/// Whether a backslash is before `i`.
fn is_escaped(pieces: &[Piece], i: usize) -> bool {
    i > 0 && has(pieces, i - 1, "\\")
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
        match pieces[i] {
            Piece::Char('\n') => open.clear(),
            Piece::Char('[') if !is_escaped(pieces, i) => open.push(i),
            Piece::Char(']') if !is_escaped(pieces, i) => {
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
            (Piece::Char('\\'), Some(c)) if "-#*_+?^~|%{}[]()!@".contains(c) && !is_escaped(&pieces, i) => {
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
    ("??", "??", Mark::Style(Style::Emphasis)),
    ("*", "*", Mark::Style(Style::Strong)),
    ("_", "_", Mark::Style(Style::Emphasis)),
    ("^", "^", Mark::Style(Style::Superscript)),
    ("~", "~", Mark::Style(Style::Subscript)),
    ("+", "+", Mark::Style(Style::Underlined)),
    ("-", "-", Mark::Style(Style::Deleted)),
    ("{{", "}}", Mark::FixedWidth),
];

/// Finds the marks of a format. Next to a letter `*a*` is text, and `{*}a{*}` is not.
fn pairs(pieces: Vec<Piece>, open: &str, close: &str, mark: Mark) -> Vec<Piece> {
    let (open_braced, close_braced) = (format!("{{{open}}}"), format!("{{{close}}}"));
    let is_sign = |i: usize, sign: &str| pieces.get(i).and_then(char_of).is_some_and(|c| sign.starts_with(c));
    // The length of the end mark at `i`.
    let end = |i: usize| {
        let is_bare = has(&pieces, i, close) && !is_letter(pieces.get(i + close.len()));
        let length = if is_bare { close.len() } else { close_braced.len() };
        (!is_escaped(&pieces, i) && (is_bare || has(&pieces, i, &close_braced))).then_some(length)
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
        let starts = [bare, braced].into_iter().flatten().filter(|_| !is_escaped(&pieces, i));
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
        let is_break = has(&pieces, i, "\\\\") && is_clean[i + 2] && !is_escaped(&pieces, i);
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
                    format(last, inner, &mut parts);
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
fn format(mark: Mark, inner: Vec<Part>, parts: &mut Vec<Part>) {
    let mut line = Vec::new();
    let end = |line: &mut Vec<Inline>, parts: &mut Vec<Part>| {
        let line = take(line);
        match mark {
            _ if line.is_empty() => {}
            Mark::Style(style) => parts.push(Part::Inline(Inline::Styled(style, line))),
            Mark::FixedWidth => parts.extend(fixed_width(line).into_iter().map(Part::Inline)),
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
