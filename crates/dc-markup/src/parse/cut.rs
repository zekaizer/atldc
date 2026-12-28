//! Takes SVG out of Markdown, before the parser reads it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use quick_xml::events::Event;
use quick_xml::{Error, Reader};

use crate::svg::Drawing;

/// Where Markdown has a tag `<svg …>` as raw HTML.
pub struct Start {
    pub place: usize,
    /// How many quotes it is in.
    pub quotes: usize,
    pub in_cell: bool,
}

/// An SVG that Markdown has as raw HTML.
pub struct Cut {
    pub drawing: Rc<Drawing>,
    pub source: String,
}

/// Takes SVG out of Markdown, and leaves the mark `<{mark}{number of the cut}:>` in its place.
///
/// The parser of Markdown would read the text in an SVG as Markdown, and end the SVG at a blank line.
pub fn cut(markdown: &str, mut starts: Vec<Start>, mark: &str, cuts: &mut Vec<Cut>) -> String {
    starts.sort_by_key(|start| (start.quotes, start.place));
    let mut found: Vec<(usize, usize, Cut)> = Vec::new();
    for starts in starts.chunk_by(|a, b| a.quotes == b.quotes) {
        let quote = Quote::new(markdown, starts[0].quotes);
        let mut ends = HashMap::new();
        let (mut scanned, mut done, mut cell_end) = (0, 0, 0);
        // A tag or a comment that does not end has all of the text read, so only a few of them may be tried.
        let mut unfinished = 0;
        for start in starts {
            let place = quote.place_of(start.place);
            if place < done {
                continue;
            }
            if place >= scanned {
                if unfinished == 16 {
                    break;
                }
                let (more, length, is_unfinished) = svg_ends(&quote.text[place..]);
                ends.extend(more.into_iter().map(|(start, end)| (place + start, place + end)));
                scanned = place + length;
                unfinished += usize::from(is_unfinished);
            }
            let Some(&end) = ends.get(&place) else { continue };
            let source_end = quote.source_of(end);
            if start.in_cell && start.place >= cell_end {
                cell_end = start.place + cell_length(&markdown[start.place..]);
            }
            if start.in_cell && source_end > cell_end {
                continue;
            }
            done = end;
            let source = &quote.text[place..end];
            let source = if start.in_cell { source.replace("\\|", "|") } else { source.to_owned() };
            // An SVG that an earlier reading did not see can have a mark of that one inside.
            if !source.contains(mark)
                && let Some(drawing) = Drawing::new(&source, "image")
            {
                found.push((start.place, source_end, Cut { drawing: Rc::new(drawing), source }));
            }
        }
    }
    found.sort_by_key(|(start, ..)| *start);
    let (mut text, mut done) = (String::new(), 0);
    for (start, end, cut) in found {
        if start >= done {
            text += &format!("{}<{mark}{}:>", &markdown[done..start], cuts.len());
            cuts.push(cut);
            done = end;
        }
    }
    text + &markdown[done..]
}

/// Up to the `|` or the line break that ends the cell of a table.
fn cell_length(text: &str) -> usize {
    let mut is_escaped = false;
    let ends = |c| {
        let ends = c == '\n' || (c == '|' && !is_escaped);
        is_escaped = c == '\\' && !is_escaped;
        ends
    };
    text.find(ends).unwrap_or(text.len())
}

/// Where the elements `svg` that start in `xml` end, up to the end of the first element or to an error. With how far that
/// is, and whether something there does not end.
///
/// An `svg` with text of its own is left out: `<svg>` and `</svg>` then are words in a text, which would not show.
fn svg_ends(xml: &str) -> (HashMap<usize, usize>, usize, bool) {
    struct Open {
        start: usize,
        is_svg: bool,
        has_text: bool,
    }
    let mut reader = Reader::from_str(xml);
    reader.config_mut().allow_dangling_amp = true;
    let mut ends = HashMap::new();
    let mut open: Vec<Open> = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(Error::Syntax(_)) => return (ends, reader.error_position() as usize, true),
            Err(_) => return (ends, reader.buffer_position() as usize, false),
        };
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(tag) => open.push(Open { start, is_svg: tag.name().as_ref() == "svg", has_text: false }),
            Event::Empty(tag) if tag.name().as_ref() == "svg" => {
                ends.insert(start, end);
            }
            Event::End(_) => {
                if let Some(Open { start, is_svg: true, has_text: false }) = open.pop() {
                    ends.insert(start, end);
                }
            }
            Event::Text(_) | Event::GeneralRef(_) => {
                if let Some(element) = open.last_mut() {
                    element.has_text |= !xml[start..end].trim().is_empty();
                }
            }
            Event::Eof => return (ends, xml.len(), false),
            _ => {}
        }
        if open.is_empty() {
            return (ends, end, false);
        }
    }
}

/// Markdown without the marks `>` of quotes at the start of its lines.
struct Quote<'a> {
    text: Cow<'a, str>,
    /// For each line, where it starts in `text` and where that is in the source.
    lines: Vec<(usize, usize)>,
}

impl<'a> Quote<'a> {
    fn new(source: &'a str, quotes: usize) -> Quote<'a> {
        if quotes == 0 {
            return Quote { text: Cow::Borrowed(source), lines: vec![(0, 0)] };
        }
        let (mut text, mut lines, mut place) = (String::new(), Vec::new(), 0);
        for line in source.split_inclusive('\n') {
            let mut rest = line;
            for _ in 0..quotes {
                match rest.trim_start_matches([' ', '\t']).strip_prefix('>') {
                    Some(quoted) => rest = quoted,
                    None => break,
                }
            }
            if rest.len() < line.len() {
                rest = rest.strip_prefix(' ').unwrap_or(rest);
            }
            place += line.len();
            lines.push((text.len(), place - rest.len()));
            text += rest;
        }
        Quote { text: Cow::Owned(text), lines }
    }

    fn place_of(&self, place: usize) -> usize {
        let line = self.lines.partition_point(|(_, start)| *start <= place).saturating_sub(1);
        self.lines[line].0 + place - self.lines[line].1
    }

    /// `end` is that of something with a length.
    fn source_of(&self, end: usize) -> usize {
        let line = self.lines.partition_point(|(start, _)| *start < end).saturating_sub(1);
        self.lines[line].1 + end - self.lines[line].0
    }
}
