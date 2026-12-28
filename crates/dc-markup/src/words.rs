//! Lines of the model as words, and the words of a line in the storage format.

use std::collections::BTreeMap;
use std::fmt;
use std::mem::take;
use std::ops::Range;
use std::slice::from_ref;

use crate::model::{Inline, Source};
use crate::origin::{Origin, Span};
use crate::storage::Writer;

/// Two are equal if they say the same.
pub enum Token<'a> {
    /// Letters and digits, a date such as `2026-12-28`, or one other character.
    Word(String),
    Space(String),
    /// The start of code, a style or a link.
    Start(&'a Inline),
    End,
    Mention(&'a Inline),
    /// A line break, an image or a footnote.
    Whole(&'a Inline),
}

impl Token<'_> {
    /// As many letters as a line of `markdown` counts for it.
    pub fn text(&self) -> &str {
        match self {
            Token::Word(text) | Token::Space(text) => text,
            Token::Mention(_) => "@",
            _ => "",
        }
    }
}

impl fmt::Debug for Token<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Token::Word(text) | Token::Space(text) => write!(f, "{text:?}"),
            Token::Start(Inline::Styled(style, _)) => write!(f, "{style:?}("),
            Token::Start(Inline::Link { to, title, .. }) => write!(f, "{to:?} {title:?}("),
            Token::Start(_) => f.write_str("code("),
            Token::End => f.write_str(")"),
            // The width of an image that has none in the text comes from its file.
            Token::Whole(Inline::Image { from: Source::Attachment(name), alt, title, width }) => {
                write!(f, "attachment {name:?} {alt:?} {title:?} {width:?}")
            }
            Token::Mention(inline) | Token::Whole(inline) => write!(f, "{inline:?}"),
        }
    }
}

/// `{#name}` is text here, whether a link goes there or not.
pub fn tokens(line: &[Inline]) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    add_line(&mut tokens, line);
    tokens
}

fn add_line<'a>(tokens: &mut Vec<Token<'a>>, line: &'a [Inline]) {
    let mut text = String::new();
    for inline in line {
        match inline {
            Inline::Text(more) => {
                text += more;
                continue;
            }
            Inline::Anchor(name) => {
                text.extend(["{#", name, "}"]);
                continue;
            }
            _ => add_text(tokens, &take(&mut text)),
        }
        match inline {
            Inline::Code(code) => {
                tokens.push(Token::Start(inline));
                add_text(tokens, code);
                tokens.push(Token::End);
            }
            Inline::Styled(_, content) | Inline::Link { content, .. } => {
                tokens.push(Token::Start(inline));
                add_line(tokens, content);
                tokens.push(Token::End);
            }
            Inline::Mention(_) => tokens.push(Token::Mention(inline)),
            _ => tokens.push(Token::Whole(inline)),
        }
    }
    add_text(tokens, &text);
}

fn add_text(tokens: &mut Vec<Token<'_>>, text: &str) {
    let kind = |c: char| if c.is_whitespace() { 0 } else { 1 + u8::from(c.is_alphanumeric()) };
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let end = match kind(first) {
            1 => first.len_utf8(),
            first => rest.find(|c| kind(c) != first).unwrap_or(rest.len()),
        };
        let end = rest.get(..DATE.len()).filter(|text| is_date(text)).map_or(end, str::len);
        let (token, after) = rest.split_at(end);
        rest = after;
        let token = token.to_owned();
        tokens.push(if kind(first) == 0 { Token::Space(token) } else { Token::Word(token) });
    }
}

const DATE: &str = "0000-00-00";

fn is_date(text: &str) -> bool {
    text.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).eq(DATE.chars())
}

fn letters(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|c| !c.is_whitespace())
}

/// Whether each start has its end.
fn is_balanced(tokens: &[Token<'_>]) -> bool {
    let mut open = 0;
    let is_open = |token: &Token<'_>| {
        match token {
            Token::Start(_) => open += 1,
            Token::End if open == 0 => return false,
            Token::End => open -= 1,
            _ => {}
        }
        true
    };
    tokens.iter().all(is_open) && open == 0
}

/// Of a line, with its `tokens`. Each start has its end.
fn write(writer: &mut Writer<'_>, tokens: &[Token<'_>]) {
    let mut open = 0;
    let mut text = String::new();
    for token in tokens {
        match token {
            Token::Word(more) | Token::Space(more) if open == 0 => text += more,
            Token::Start(inline) | Token::Mention(inline) | Token::Whole(inline) if open == 0 => {
                writer.line(&[Inline::Text(take(&mut text))]);
                writer.line(from_ref(inline));
            }
            _ => {}
        }
        match token {
            Token::Start(_) => open += 1,
            Token::End => open -= 1,
            _ => {}
        }
    }
    writer.line(&[Inline::Text(text)]);
}

/// Where a letter is.
#[derive(Clone, Default)]
struct Letter {
    /// `None` is a letter that an element shows by itself, such as one of the name of a user. Only the first one of these
    /// has a start, and only the last one an end. Texts without a tag between have one number.
    text: Option<usize>,
    start: Option<usize>,
    end: Option<usize>,
}

/// Each letter of a line in `storage`. `None` is a line that does not have the letters of the tokens.
fn find(storage: &str, spans: &[Span], tokens: &[Token<'_>]) -> Option<Vec<Letter>> {
    let shown: Vec<char> = tokens.iter().flat_map(|token| letters(token.text())).collect();
    let mut found = vec![Letter::default(); shown.len()];
    let (mut number, mut end) = (0, None);
    for Span { is_text, letters: of, place } in spans {
        let (shown, found) = (shown.get(of.clone())?, found.get_mut(of.clone())?);
        if *is_text {
            number += usize::from(end != Some(place.start));
            end = Some(place.end);
            let text = &storage[place.clone()];
            if letters(text).eq(shown.iter().copied()) {
                let places = text.char_indices().filter(|(_, c)| !c.is_whitespace());
                for (letter, (at, c)) in found.iter_mut().zip(places) {
                    let start = place.start + at;
                    *letter = Letter { text: Some(number), start: Some(start), end: Some(start + c.len_utf8()) };
                }
                continue;
            } else if let ([letter], true) = (&mut *found, text.starts_with('&')) {
                *letter = Letter { text: Some(number), start: Some(place.start), end: Some(place.end) };
                continue;
            }
        }
        if let Some(first) = found.first_mut().filter(|letter| letter.text.is_none()) {
            first.start = first.start.or(Some(place.start));
        }
        if let Some(last) = found.last_mut().filter(|letter| letter.text.is_none()) {
            last.end = last.end.or(Some(place.end));
        }
    }
    Some(found)
}

/// Where the white space before the letter at `at` starts. `None` if that is not all of it.
fn before_space(storage: &str, at: usize) -> Option<usize> {
    let text = storage[..at].trim_end();
    let mut rest = text;
    while rest.ends_with('>') {
        rest = &rest[..rest.rfind('<')?];
    }
    let has_more = rest.ends_with(char::is_whitespace) || rest.ends_with("&nbsp;");
    (text.len() < at && !has_more).then_some(text.len())
}

/// Where the white space behind the letter that ends at `at` ends. `None` if that is not all of it.
fn after_space(storage: &str, at: usize) -> Option<usize> {
    let text = storage[at..].trim_start();
    let mut rest = text;
    while rest.starts_with('<') {
        rest = &rest[rest.find('>')? + 1..];
    }
    let has_more = rest.starts_with(char::is_whitespace) || rest.starts_with("&nbsp;");
    (text.len() < storage.len() - at && !has_more).then_some(storage.len() - text.len())
}

/// What a line says.
pub fn line_key(line: &[Inline]) -> String {
    format!("{:?}", tokens(line))
}

/// The links of `line` in `storage`, with the `line_key` of each. The spans are those of the line.
pub fn links<'s>(storage: &'s str, spans: &[Span], line: &[Inline]) -> Vec<(String, &'s str)> {
    let (mut found, mut open, mut count) = (Vec::new(), Vec::new(), 0);
    for token in tokens(line) {
        match token {
            Token::Start(inline) => open.push((inline, count)),
            Token::End => {
                let Some((inline @ Inline::Link { .. }, start)) = open.pop() else { continue };
                let element = spans.iter().filter(|span| !span.is_text && span.letters == (start..count));
                let mut element = element.filter_map(|span| storage.get(span.place.clone()));
                let link = element.find(|text| text.starts_with("<a ") || text.starts_with("<ac:link"));
                found.extend(link.map(|link| (line_key(from_ref(inline)), link)));
            }
            _ => count += letters(token.text()).count(),
        }
    }
    found
}

/// Whether the end of `text`, which starts with a cell, is in an item of a list in it.
fn is_in_item(text: &str) -> bool {
    let mut depth = 0;
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        if rest.starts_with("<![CDATA[") {
            rest = rest.find("]]>").map_or("", |end| &rest[end..]);
            continue;
        }
        let tag = rest.split_inclusive('>').next().unwrap_or(rest);
        rest = &rest[tag.len()..];
        let name = tag.trim_start_matches(['<', '/']).split(|c: char| c.is_whitespace() || "/>".contains(c)).next();
        if matches!(name, Some("li" | "ac:task-body")) && !tag.ends_with("/>") {
            depth += if tag.starts_with("</") { -1 } else { 1 };
        }
    }
    depth > 0
}

/// The numbers of the tokens that stay, in pairs.
pub type Common<'a> = &'a dyn Fn(&[Token<'_>], &[Token<'_>]) -> Vec<(usize, usize)>;

/// What takes the place of which pieces of `storage` to make `new` of the line `old`, which is at `origin`. `None` is a
/// line where another change than one inside of a text is necessary.
///
/// What is new goes right behind the word before it, into the same element.
pub fn changes(
    storage: &str,
    origin: &Origin,
    old: &[Inline],
    new: &[Inline],
    common: Common<'_>,
    writer: &mut Writer<'_>,
) -> Option<Vec<(Range<usize>, String)>> {
    let (old, new) = (tokens(old), tokens(new));
    let found = find(storage, &origin.spans, &old)?;
    // How many letters are before each token.
    let mut before = vec![0];
    old.iter().for_each(|token| before.push(before[before.len() - 1] + letters(token.text()).count()));
    // What has letters, so that a place next to it is known.
    let is_word = |token: Option<&Token<'_>>| matches!(token, Some(Token::Word(_) | Token::Mention(_)));
    let is_space = |token: &Token<'_>| matches!(token, Token::Space(_));
    let place = |gone: Range<usize>, come: &[Token<'_>]| -> Option<Range<usize>> {
        let (start, end) = (before[gone.start], before[gone.end]);
        let left = || found.get(start.checked_sub(1)?)?.end.filter(|_| is_word(old.get(gone.start.wrapping_sub(1))));
        let right = || found.get(end)?.start.filter(|_| is_word(old.get(gone.end)));
        if gone.is_empty() {
            return left().or_else(right).map(|at| at..at);
        }
        let (from, to) = if start == end {
            (left()?, right()?)
        } else {
            let (first, last) = (found[start].start?, found[end - 1].end?);
            let from = if is_space(&old[gone.start]) { before_space(storage, first)? } else { first };
            let to = if is_space(&old[gone.end - 1]) { after_space(storage, last)? } else { last };
            (from, to)
        };
        let piece = storage.get(from..to)?;
        if let ([Token::Word(date)], [Token::Word(new)]) = (&old[gone], come)
            && is_date(date)
            && is_date(new)
            && piece.starts_with("<time ")
        {
            let at = from + piece.find(date)?;
            return Some(at..at + date.len());
        }
        let is_text = found[start..end].iter().all(|letter| letter.text.is_some());
        (is_text && !piece.contains('<')).then_some(from..to)
    };
    // The text of a parameter has no elements.
    let is_parameter = |place: &Range<usize>| {
        let tag = storage[..place.start].rfind('<').map(|at| &storage[at..]);
        tag.is_some_and(|tag| tag.starts_with("<ac:parameter"))
    };
    // A new line there would be a part of the item, whatever it looks like.
    let start = origin.places.first().map(|place| place.start);
    let is_in_item =
        |place: &Range<usize>| start.and_then(|start| storage.get(start..place.start)).is_some_and(is_in_item);
    let mut changes = Vec::new();
    let mut pairs = common(&old, &new);
    pairs.push((old.len(), new.len()));
    let (mut next_old, mut next_new, mut least) = (0, 0, 0);
    for (i, j) in pairs {
        let (mut gone, mut come) = (next_old..i, next_new..j);
        (next_old, next_new) = (i + 1, j + 1);
        if gone.is_empty() && come.is_empty() {
            continue;
        }
        if old[gone.clone()].iter().any(|token| !is_word(Some(token)) && !is_space(token)) {
            return None;
        }
        // "b " after "a " is the same as " b" after "a". The first of these places that has one element counts.
        let mut change = None;
        loop {
            let come_now = &new[come.clone()];
            let has_break = come_now.iter().any(|token| matches!(token, Token::Whole(Inline::Break)));
            let has_elements = come_now.iter().any(|token| !matches!(token, Token::Word(_) | Token::Space(_)));
            if is_balanced(come_now)
                && let Some(place) = place(gone.clone(), come_now)
                && !(has_elements && is_parameter(&place))
                && !(has_break && is_in_item(&place))
            {
                change = Some((place, come.clone()));
            }
            let last = if gone.is_empty() { &new[come.end - 1] } else { &old[gone.end - 1] };
            let is_same = |token: &Token<'_>| format!("{token:?}") == format!("{last:?}");
            if gone.start == least || !gone.is_empty() && !come.is_empty() || !is_same(&old[gone.start - 1]) {
                break;
            }
            (gone, come) = (gone.start - 1..gone.end - 1, come.start - 1..come.end - 1);
        }
        changes.push(change?);
        least = i;
    }
    // An element without any text is gone, or shows something else.
    let mut texts: BTreeMap<usize, (Range<usize>, bool)> = BTreeMap::new();
    for letter in &found {
        let (Some(text), Some(start), Some(end)) = (letter.text, letter.start, letter.end) else { continue };
        let is_gone = |(place, _): &(Range<usize>, _)| place.start <= start && end <= place.end;
        let (place, has_letters) = texts.entry(text).or_insert((start..end, false));
        place.end = end;
        *has_letters |= !changes.iter().any(is_gone);
    }
    for (place, _) in texts.into_values().filter(|(_, has_letters)| !has_letters) {
        let is_next = |new: &Range<usize>| place.start <= new.end && new.start <= place.end;
        let is_new = |come: &Range<usize>| new[come.clone()].iter().any(|token| !is_space(token));
        let around = (storage[..place.start].trim_end(), storage[place.end..].trim_start());
        let is_alone = !around.0[around.0.rfind('<')?..].starts_with("</")
            && around.0.ends_with('>')
            && around.1.starts_with("</");
        if is_alone && !changes.iter().any(|(new, come)| is_next(new) && is_new(come)) {
            return None;
        }
    }
    let written = changes.into_iter().map(|(place, come)| {
        write(writer, &new[come]);
        (place, take(&mut writer.text))
    });
    Some(written.collect())
}
