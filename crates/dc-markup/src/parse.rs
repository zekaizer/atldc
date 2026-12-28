//! Reads Markdown into the model. No other file knows the parser.

mod cut;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::take;
use std::rc::Rc;
use std::sync::Arc;

use comrak::arena_tree::NodeEdge;
use comrak::nodes::{
    CalloutFold, ListType, Node, NodeCallout, NodeCodeBlock, NodeLink, NodeList, NodeTable, NodeValue, TableAlignment,
};
use comrak::options::BrokenLinkReference;
use comrak::{Anchorizer, Arena, Options, ResolvedReference, parse_document};
use quick_xml::escape::{resolve_html5_entity, unescape_with};
use quick_xml::events::attributes::Attributes;

use crate::model::{Align, Block, Cell, Inline, Kind, Macro, Source, Style, Target, Task, is_name, pixels, plain};
use crate::raster::has_image_ending;
use crate::svg::{Drawing, is_hash, is_in_stem, percent_decoded};
use crate::theme::Images;
use crate::{CodeBlock, Draw, Image, Lost};
use cut::{Cut, Start, cut};

const LEVELS: usize = 200;

const SVG_TAG: &str = "<svg";

/// Both servers keep links with these schemes. They drop others, or show an error in their place.
pub const SCHEMES: &[&str] = &["http", "https", "ftp", "mailto", "file"];

/// The elements of HTML that start and end a line.
const LINES: &str = "address article aside blockquote body caption center colgroup dd details dialog dir div dl dt \
    fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 head header hgroup hr html legend li main menu nav ol \
    optgroup option p pre search section summary table tbody td tfoot th thead title tr ul";

/// The elements of HTML that stay in a line.
const IN_LINES: &str = "a abbr acronym audio b bdi bdo big blink button canvas cite code data datalist del dfn em font \
    i iframe ins kbd label map mark marquee meter nobr noscript object output picture progress q rp rt ruby s samp \
    script select slot small span strike strong style sub sup template textarea time tt u var video";

/// The elements of HTML that have no end tag.
const EMPTY: &str = "area base br col embed hr img input link meta source track wbr";

/// An error is a text that is nested too deep. `file` gives the content of an image file by its relative path.
///
/// The images are those that the blocks have as attachments. `limits` is for those without a width.
pub fn parse(
    markdown: &str,
    file: &dyn Fn(&str) -> Option<Vec<u8>>,
    draw: Draw<'_>,
    limits: Option<Images>,
) -> Result<(Vec<Block>, Lost, Vec<Image>), String> {
    let Parsed { blocks, lost, images, .. } = parse_with(markdown, file, draw, limits, None)?;
    let mut all = Lost::default();
    lost.into_iter().for_each(|lost| all.extend(lost));
    Ok((blocks, all, images))
}

/// What is there already where the text goes to.
#[derive(Clone, Copy)]
pub struct Present<'s> {
    /// The Markdown of the body that the text takes the place of. `None` is this Markdown itself.
    pub old: Option<&'s Parsed>,
    /// Of the attachments.
    pub names: &'s HashSet<String>,
    /// Whether the attachment of this name has this content.
    pub is_same: &'s dyn Fn(&str, &[u8]) -> bool,
    /// The attachments that are drawn from a code block.
    pub diagrams: &'s [(CodeBlock, Rc<Drawing>)],
}

pub struct Parsed {
    pub blocks: Vec<Block>,
    /// For each of the blocks.
    pub lost: Vec<Lost>,
    pub images: Vec<Image>,
    /// The code blocks that are images in `blocks`, by the names of those.
    pub diagrams: HashMap<String, CodeBlock>,
    /// What links can go to in the text.
    targets: Targets,
    /// What links name that the text does not have. They are links all the same, as the body has them.
    pub missing: BTreeSet<String>,
}

type Targets = HashMap<String, Goal>;

/// What a link goes to by a name.
#[derive(Clone)]
enum Goal {
    /// An anchor of this name.
    Anchor,
    /// As in `Target::Heading`.
    Heading { text: String, earlier: usize },
}

/// As `parse`. An image that is attached already stays the attachment that it is: one that the text shows by a path, as a
/// saved text does, and one that is drawn from the same code block. A link of the old text stays without its target.
pub fn parse_with(
    markdown: &str,
    file: &dyn Fn(&str) -> Option<Vec<u8>>,
    draw: Draw<'_>,
    limits: Option<Images>,
    present: Option<Present<'_>>,
) -> Result<Parsed, String> {
    let too_deep = || Err(format!("the Markdown is nested deeper than {LEVELS} levels"));
    let mut source = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let mark = free_mark(&source);
    let mut cuts = Vec::new();
    // The text of an SVG can hide the start of the next one from the parser, so the rest is read again without it. The
    // limit keeps the time in proportion to the text.
    for _ in 0..4 {
        let before = cuts.len();
        source = cut(&source, svg_starts(&source), &mark, &mut cuts);
        if cuts.len() == before {
            break;
        }
    }
    let sign = free_sign(&source);
    let (source, marked) = mark_labels(&source, &sign);
    let source = keep_text(&source, &mark);
    let arena = Arena::new();
    let mut options = options();
    let resolve = |link: BrokenLinkReference<'_>| {
        let label = link.original.strip_suffix(&format!("\\{sign}"))?;
        let label = label.replace(&format!("{sign}{sign}\\"), "").replace(&sign, "");
        // The first bracket of a label can be in code. The parser then takes one before it.
        marked.contains(&joined(&label)).then(|| ResolvedReference::new(format!("{sign}{label}"), ""))
    };
    options.parse.broken_link_callback = Some(Arc::new(resolve));
    let root = parse_document(&arena, &source, &options);
    if depth(root) > LEVELS {
        return too_deep();
    }
    let is_label = |node: &Node<'_>| matches!(&node.data().value, NodeValue::Link(link) | NodeValue::Image(link) if link.url.starts_with(&sign));
    // What is inside is the label again, with the formats that its signs make.
    for label in root.descendants().filter(is_label).collect::<Vec<_>>() {
        label.children().collect::<Vec<_>>().into_iter().for_each(|child| child.detach());
    }
    let lines: Vec<_> = source.split('\n').collect();
    let line_numbers = line_numbers(&lines, &mark, &cuts);
    let link = |node: Node<'_>| match &node.data().value {
        NodeValue::Link(link) | NodeValue::Image(link) => link.url.strip_prefix('#').map(str::to_owned),
        _ => None,
    };
    let linked = root.descendants().filter_map(link).collect();
    let input = Input { lines, line_numbers, linked, mark, sign: sign.clone(), cuts, file, draw, limits, present };
    // A link can go to a heading below it, so the first reading finds the targets for the second.
    let mut first = Parser::new(&input);
    first.document(root);
    if first.too_deep {
        return too_deep();
    }
    let Parser { found: targets, drawings, drawn, .. } = first;
    let mut parser = Parser { references: references(root), targets, drawings, drawn, ..Parser::new(&input) };
    let (blocks, lost) = parser.document(root);
    let Parser { images, diagrams, targets, missing, .. } = parser;
    Ok(Parsed { blocks, lost, images, diagrams, targets, missing })
}

/// The start of what `cut` leaves in place of an SVG, `svg:{number}:`. The source has it nowhere, and as `<svg:…>` it is
/// a link by the rules of Markdown: like the tag it stands for, it is one piece, and does not end a paragraph.
fn free_mark(source: &str) -> String {
    let used: HashSet<&str> = source.split("svg:").skip(1).filter_map(|rest| rest.split(':').next()).collect();
    let free = (0..=used.len()).find(|number| !used.contains(number.to_string().as_str()));
    format!("svg:{}:", free.unwrap_or_default())
}

/// One or more of U+FDD0, which is no character of a text. The source does not have as many in a row.
fn free_sign(source: &str) -> String {
    let longest = source.split(|c| c != '\u{fdd0}').map(|run| run.chars().count()).max().unwrap_or_default();
    "\u{fdd0}".repeat(longest + 1)
}

/// Puts `sign` at the end of each label, and between it and what the parser would take together with it: the label of
/// another link before or behind it, the colon of a definition, and words in parentheses. At the end a backslash is
/// before it, as the mark of a format there ends the format only if a punctuation character follows, like the bracket.
///
/// The parser takes no label with a bracket in it, so such a bracket gets a backslash behind two signs. `clean` takes it
/// out. A label that stays text has `sign` behind its first bracket: one in the text of a link, which would be none, and
/// one of a macro that the notation cannot have.
///
/// Also gives the others, as `joined` has them.
fn mark_labels(source: &str, sign: &str) -> (String, HashSet<String>) {
    let mut marked = HashSet::new();
    let labels = labels(source);
    let linked = linked(source, &labels, sign);
    let (mut text, mut done) = (String::new(), 0);
    for (i, (start, label)) in labels.into_iter().enumerate() {
        let is_linked = linked.contains(&i);
        let is_behind_label = !is_linked && done < start && source[..start].ends_with(']');
        text += &source[done..start];
        let Some(label) = label else {
            done = start + "[".len();
            text.extend([&source[start..done], sign]);
            continue;
        };
        text += if is_linked { "\\[" } else { "[" };
        if is_behind_label {
            text.insert_str(text.len() - "[".len(), sign);
        }
        text += if is_linked { sign } else { "" };
        let escape = if is_linked { "\\".to_owned() } else { format!("{sign}{sign}\\") };
        let (mut escaped, mut from) = (String::new(), 0);
        for (at, _) in label.match_indices(['[', ']']).filter(|(at, _)| !is_escaped(label, *at)) {
            escaped.extend([&label[from..at], &escape]);
            from = at;
        }
        escaped += &label[from..];
        text.extend([&*escaped, "\\", if is_linked { "" } else { sign }, "]"]);
        done = start + "[]".len() + label.len();
        text += if !is_linked && source[done..].starts_with(['[', ':', '(']) { sign } else { "" };
        if !is_linked {
            marked.insert(joined(&escaped.replace(sign, "")));
        }
    }
    (text + &source[done..], marked)
}

/// `label` without what the parser can take out: where a line of it ends, and before a `|` in a table.
fn joined(label: &str) -> String {
    label.replace(|c: char| c.is_whitespace() || matches!(c, '>' | '\\'), "")
}

/// The numbers of those of `labels` that are in the text of a link.
fn linked(source: &str, labels: &[(usize, Option<&str>)], sign: &str) -> HashSet<usize> {
    if labels.first().is_none_or(|(start, _)| !source[*start..].contains("](") && !source[*start..].contains("][")) {
        return HashSet::new();
    }
    let (mut text, mut done) = (String::new(), 0);
    for (i, (start, label)) in labels.iter().enumerate() {
        let behind = start + "[".len();
        let (from, number, end) = match label {
            Some(label) => (*start, i.to_string(), behind + label.len() + "]".len()),
            None => (behind, String::new(), behind),
        };
        text.extend([&source[done..from], sign, &number, sign]);
        done = end;
    }
    text += &source[done..];
    let arena = Arena::new();
    let root = parse_document(&arena, &text, &options());
    let mut found = HashSet::new();
    let numbers =
        |text: &str| text.split(sign).skip(1).step_by(2).filter_map(|number| number.parse().ok()).collect::<Vec<_>>();
    for node in root.descendants() {
        let NodeValue::Link(link) = &node.data().value else { continue };
        // The text of `<https://a.b/[~kim]>` is its address, where a backslash is no escape.
        let address = numbers(&link.url);
        for node in node.descendants() {
            if let NodeValue::Text(text) = &node.data().value {
                found.extend(numbers(text).into_iter().filter(|number: &usize| !address.contains(number)));
            }
        }
    }
    found
}

/// What is meant as a mention or a macro: where its first bracket is, and what is between its brackets. That is `None` for
/// a macro that the notation cannot have, and for its second bracket, if words in parentheses would make a link of it.
fn labels(text: &str) -> Vec<(usize, Option<&str>)> {
    let (mut labels, mut from) = (Vec::new(), 0);
    while let Some(start) = text[from..].find('[').map(|at| from + at) {
        from = start + 1;
        let rest = &text[from..];
        let is_macro = macro_name(rest).is_some();
        let is_mention = || {
            let is_name = |name: &str| !name.starts_with(['~', ']', ' ', '\t', '\n']) && !name.starts_with("\\]");
            rest.strip_prefix('~').is_some_and(is_name)
        };
        if !is_macro && !is_mention() || is_escaped(text, start) {
            continue;
        }
        let is_image = text[..start].ends_with('!') && !is_escaped(text, start - 1);
        match label(rest) {
            // It is the text of a link.
            Some(label) if becomes_link(&rest[label.len() + 1..], is_image) => {}
            Some(label) if meant(label).is_some() => {
                from += label.len() + 1;
                labels.push((start, Some(label)));
            }
            label if is_macro => {
                labels.push((start, None));
                let end = label.map(|label| from + label.len()).filter(|end| text[end + 1..].starts_with('('));
                labels.extend(end.map(|end| (end, None)));
            }
            _ => {}
        }
    }
    labels.sort_by_key(|(start, _)| *start);
    labels
}

/// `text` of a heading as Confluence has it in the anchor: with the values of a macro, and nothing for a mention.
pub(crate) fn in_anchor(text: &str) -> String {
    let (mut shown, mut done) = (String::new(), 0);
    for (start, label) in labels(text) {
        let Some(label) = label else { continue };
        shown += &text[done..start];
        shown.extend(Macro::read(label).into_iter().flat_map(|read| read.parameters).map(|(_, value)| value));
        done = start + "[]".len() + label.len();
    }
    shown + &text[done..]
}

/// The name of the macro that `text` stands for, which is behind a bracket. With a parameter it is one without the colon
/// too, which the notation cannot have.
fn macro_name(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("macro ")?;
    let (name, rest) = rest.split_at(rest.find([':', ']', ' '])?);
    let is_key = |rest: &str| rest.split_once('=').is_some_and(|(key, _)| is_name(key));
    (is_name(name) && rest.strip_prefix(' ').is_none_or(is_key)).then_some(name)
}

/// Whether `text`, which is behind a label, makes a link of it that a server can have, or an image. Other words in
/// parentheses are a text there, like the role of somebody.
pub(crate) fn becomes_link(text: &str, is_image: bool) -> bool {
    destination(text).is_some_and(|url| {
        is_image
            || url.starts_with('#')
            || attachment(url).is_some()
            // A page can have a link to an app, as in `slack://user`.
            || scheme(url).is_some_and(|scheme| {
                SCHEMES.contains(&scheme.as_str()) || url[scheme.len()..].starts_with("://")
            })
    })
}

/// Where the link goes to that has `text` behind its second bracket, by the rules of the parser.
fn destination(text: &str) -> Option<&str> {
    let space = [' ', '\t', '\n', '\u{b}', '\u{c}'];
    let rest = text.strip_prefix('(')?.trim_start_matches(space);
    let (url, rest) = if let Some(rest) = rest.strip_prefix('<') {
        let (url, rest) = rest.split_at(unescaped(rest, |c| matches!(c, '<' | '>' | '\n'))?);
        (url, rest.strip_prefix('>')?)
    } else {
        let mut depth = 0;
        let end = unescaped(rest, |c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            c == ' ' || c.is_ascii_control() || !(0..=32).contains(&depth)
        });
        rest.split_at(end.filter(|_| depth <= 0)?)
    };
    let mut end = rest.trim_start_matches(space);
    if end.len() < rest.len()
        && let Some(start @ ('"' | '\'' | '(')) = end.chars().next()
    {
        let title = &end[1..];
        end = &title[unescaped(title, |c| c == start || start == '(' && c == ')')?..];
        end = end.strip_prefix(if start == '(' { ')' } else { start })?.trim_start_matches(space);
    }
    let link = &text[..text.len() - end.len()];
    // The paragraph ends there.
    let is_cut = link.match_indices('\n').any(|(at, _)| is_blank_line(&link[at + 1..]));
    (end.starts_with(')') && !is_cut).then_some(url)
}

/// Where the first character is that `is_end` says yes to and that has no backslash.
fn unescaped(text: &str, mut is_end: impl FnMut(char) -> bool) -> Option<usize> {
    let mut is_escaped = false;
    text.find(|c: char| {
        let was_escaped = take(&mut is_escaped) && c.is_ascii_punctuation();
        is_escaped = c == '\\' && !was_escaped;
        !was_escaped && is_end(c)
    })
}

/// The name of the file, of a target that names one.
fn attachment(url: &str) -> Option<&str> {
    url.strip_prefix("attachment:").filter(|name| !name.is_empty())
}

/// Whether `text` starts with a line that has nothing in it but the marks of quotes.
fn is_blank_line(text: &str) -> bool {
    text.trim_start_matches([' ', '\t', '>']).starts_with('\n')
}

fn is_escaped(text: &str, at: usize) -> bool {
    text[..at].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
}

/// The label at the start of `text`, which is behind a bracket. It can have pairs of brackets in it, but no link, note or
/// other label.
pub(crate) fn label(text: &str) -> Option<&str> {
    // There a backslash is a part of the value, and so is a bracket behind it.
    let is_macro = text.starts_with("macro ");
    let (mut depth, mut is_escaped) = (0, false);
    for (at, c) in text.char_indices() {
        let rest = &text[at + c.len_utf8()..];
        let was_escaped = take(&mut is_escaped);
        match c {
            '\\' => is_escaped = !was_escaped,
            '[' | ']' if was_escaped && !is_macro => {}
            '[' if !was_escaped && (rest.starts_with(['~', '^']) || rest.starts_with("macro ")) => return None,
            '[' => depth += 1,
            ']' if depth == 0 => return Some(&text[..at]),
            ']' if !was_escaped && rest.starts_with(['(', '[']) => return None,
            ']' => depth -= 1,
            // The paragraph ends here.
            '\n' if is_blank_line(rest) => return None,
            _ => {}
        }
    }
    None
}

/// The mention or the macro of a label.
pub(crate) fn meant(label: &str) -> Option<Inline> {
    let is_macro = label.starts_with("macro ");
    let mut text = String::new();
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if !is_macro => text.push(chars.next_if(char::is_ascii_punctuation).unwrap_or(c)),
            // The white space around the end of a line is one space.
            '\n' => {
                text.truncate(text.trim_end().len());
                text.push(' ');
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
            }
            _ => text.push(c),
        }
    }
    match text.strip_prefix('~') {
        Some(name) => Some(Inline::Mention(name.trim().to_owned())),
        None => Macro::read(&text).map(Inline::Macro),
    }
}

/// Whether the notation for `shown` is that macro again.
pub(crate) fn is_notation(shown: &Macro) -> bool {
    let text = shown.to_string();
    label(&text[1..]).is_some_and(|label| {
        label.len() + "[]".len() == text.len() && matches!(meant(label), Some(Inline::Macro(read)) if read == *shown)
    })
}

fn svg_starts(source: &str) -> Vec<Start> {
    if !source.contains(SVG_TAG) {
        return Vec::new();
    }
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options());
    if depth(root) > LEVELS {
        return Vec::new();
    }
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let ends = lines.iter().scan(0, |end, line| {
        *end += line.len();
        Some(*end)
    });
    let ends: Vec<usize> = ends.collect();
    let start_of = |line: usize| ends[line] - lines[line].len();
    let mut starts = Vec::new();
    for node in root.descendants() {
        let position = node.data().sourcepos.start;
        let first = position.line - 1;
        let mut places = Vec::new();
        match &node.data().value {
            NodeValue::HtmlInline(_) => places.push(start_of(first) + position.column - 1),
            // The parser takes the marks of lists and quotes off the start of a line, and turns some tabs into spaces.
            NodeValue::HtmlBlock(html) => {
                for (line, text) in (first..lines.len()).zip(html.literal.split('\n')) {
                    let tags = text.rmatch_indices(SVG_TAG).zip(lines[line].rmatch_indices(SVG_TAG));
                    places.extend(tags.map(|(_, (place, _))| start_of(line) + place));
                }
            }
            // `[a]: <svg …>` is the definition of a link to `svg …`.
            NodeValue::LinkReferenceDefinition(definition) if definition.url.starts_with("svg") => {
                let start = start_of(first) + position.column - 1;
                places.extend(source.get(start..).and_then(|text| text.find(SVG_TAG)).map(|place| start + place));
            }
            _ => {}
        }
        places.retain(|place| source.get(*place..).is_some_and(|html| starts_with_tag(html, SVG_TAG)));
        if places.is_empty() {
            continue;
        }
        let around = |is: fn(&NodeValue) -> bool| node.ancestors().filter(|node| is(&node.data().value)).count();
        let quotes = around(|value| matches!(value, NodeValue::BlockQuote | NodeValue::Callout(_)));
        let in_cell = around(|value| matches!(value, NodeValue::TableCell)) > 0;
        starts.extend(places.into_iter().map(|place| Start { place, quotes, in_cell }));
    }
    starts
}

fn options() -> Options<'static> {
    let mut options = Options::default();
    let extension = &mut options.extension;
    extension.table = true;
    extension.tasklist = true;
    extension.strikethrough = true;
    // A single tilde then is a node of its own, which becomes text again: `10~20, 30~40` strikes nothing out.
    extension.subscript = true;
    extension.autolink = true;
    extension.cjk_friendly_emphasis = true;
    extension.ofm_callouts = true;
    extension.footnotes = true;
    // Without these a line like `[INFO]: done` goes away and leaves no trace.
    options.parse.leave_link_reference_definitions = true;
    options.parse.leave_footnote_definitions = true;
    options
}

/// Escapes what is the definition of a link by the rules of Markdown but reads as text, like `[INFO]: done`. It has no
/// URL, and no link uses it. A mark of `cut` is no URL, and what has one in it became a definition only by the cut.
fn keep_text(source: &str, mark: &str) -> String {
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options());
    let used = references(root);
    let lines: Vec<usize> = std::iter::once(0).chain(source.match_indices('\n').map(|(end, _)| end + 1)).collect();
    let (mut text, mut done) = (String::new(), 0);
    let mut kept: Option<Node<'_>> = None;
    for item in root.descendants() {
        let node = item.data();
        let NodeValue::LinkReferenceDefinition(definition) = &node.value else { continue };
        let is_unused = !used.contains(&definition.normalized_label) && !matches!(definition.url.as_str(), "" | "#");
        let is_text = is_unused && scheme(&definition.url).is_none_or(|scheme| scheme == "svg");
        let has_mark = definition.title.contains(mark) || definition.url.find(mark).is_some_and(|place| place > 0);
        let start = lines[node.sourcepos.start.line - 1];
        let place = start + node.sourcepos.start.column - 1;
        let is_behind_text = kept.zip(item.previous_sibling()).is_some_and(|(kept, before)| before.same_node(kept));
        if is_text || has_mark {
            text.extend([&source[done..place], "\\"]);
            done = place;
            kept = Some(item);
        } else if is_behind_text && is_unused {
            // It goes on with the paragraph, like `[link]: https://…` in a list of names and values.
            kept = Some(item);
        } else if is_behind_text {
            // A definition cannot start inside a paragraph, so a blank line in the same quotes ends the text before it.
            text.extend([&source[done..start], source[start..place].trim_end(), "\n"]);
            done = start;
        }
    }
    text + &source[done..]
}

/// The anchors that headings with these texts have on GitHub.
pub(crate) fn slugs(headings: &[String]) -> Vec<String> {
    let mut slugs = Anchorizer::new();
    headings.iter().map(|text| slugs.anchorize(text)).collect()
}

/// The labels of link definitions that are in use.
fn references(root: Node<'_>) -> HashSet<String> {
    let label = |node: Node<'_>| match &node.data().value {
        NodeValue::Link(link) | NodeValue::Image(link) => link.reference.clone(),
        _ => None,
    };
    root.descendants().filter_map(label).collect()
}

/// Does not recurse, so no text is too deep for it.
fn depth(root: Node<'_>) -> usize {
    let mut depth = 0;
    let mut deepest = 0;
    for edge in root.traverse() {
        match edge {
            NodeEdge::Start(_) => depth += 1,
            NodeEdge::End(_) => depth -= 1,
        }
        deepest = deepest.max(depth);
    }
    deepest
}

/// A child of a node, or a part of one that is raw HTML.
enum Piece<'a> {
    Node(Node<'a>),
    Text(String),
    /// Names what is lost here.
    Lost(&'static str),
    /// What is between the brackets of a mark that `cut` can have left.
    Mark(String),
    /// A tag of `EMPTY`.
    Single(Tag),
    /// With the number of pieces before its end tag.
    Start(Tag, usize),
    End(Tag),
    /// The end of a block of raw HTML.
    Edge,
}

struct Tag {
    name: &'static str,
    attributes: bool,
    source: String,
}

fn pieces<'a>(parent: Node<'a>) -> Vec<Piece<'a>> {
    let mut pieces = Vec::new();
    for node in parent.children() {
        match &node.data().value {
            NodeValue::HtmlInline(html) => take_apart(html, &mut pieces),
            NodeValue::HtmlBlock(html) => {
                take_apart(&html.literal, &mut pieces);
                pieces.push(Piece::Edge);
            }
            _ => pieces.push(Piece::Node(node)),
        }
    }
    pair(&mut pieces);
    pieces
}

/// What only looks like a tag is text.
fn take_apart(html: &str, pieces: &mut Vec<Piece<'_>>) {
    let mut comments = true;
    let (mut start, mut at) = (0, 0);
    while let Some(next) = html[at..].find('<') {
        let open = at + next;
        let rest = &html[open..];
        let found = if comments && rest.starts_with("<!--") {
            let end = rest[2..].find("-->");
            comments = end.is_some();
            end.map(|end| (2 + end + 3, Piece::Lost("HTML comment")))
        } else {
            tag(rest).or_else(|| mark(rest))
        };
        at = open + 1;
        if let Some((length, piece)) = found {
            pieces.push(Piece::Text(decode(&html[start..open])));
            pieces.push(piece);
            start = open + length;
            at = start;
        } else if starts_with_tag(rest, "<img") {
            pieces.push(Piece::Lost("<img>"));
        } else if starts_with_tag(rest, SVG_TAG) {
            pieces.push(Piece::Lost("broken SVG"));
        }
    }
    pieces.push(Piece::Text(decode(&html[start..])));
}

/// The element of HTML with this name, in lower case.
pub fn element(name: &str) -> Option<&'static str> {
    [LINES, IN_LINES, EMPTY].iter().flat_map(|names| names.split(' ')).find(|known| known.eq_ignore_ascii_case(name))
}

/// The tag that `html` starts with, and its length.
fn tag<'a>(html: &str) -> Option<(usize, Piece<'a>)> {
    let inner = html.strip_prefix('<')?;
    let (is_end, inner) = inner.strip_prefix('/').map_or((false, inner), |inner| (true, inner));
    let (name, rest) = inner.split_at(inner.find(|c: char| !c.is_ascii_alphanumeric())?);
    let name = element(name)?;
    if !rest.starts_with(['>', '/', ' ', '\t', '\n']) {
        return None;
    }
    let mut end = 0;
    loop {
        end += rest[end..].find(['"', '\'', '<', '>'])?;
        match rest.as_bytes()[end] {
            b'>' => break,
            b'<' => return None,
            quote => end += 2 + rest[end + 1..].find(char::from(quote))?,
        }
    }
    let attributes = !rest[..end].trim_end_matches('/').trim().is_empty();
    let length = html.len() - rest.len() + end + 1;
    let tag = Tag { name, attributes, source: html[..length].to_owned() };
    match (is_end, is_one_of(EMPTY, name)) {
        (true, true) => None,
        (true, false) => Some((length, Piece::End(tag))),
        // `Vec<Input>` is text: such an element does nothing without attributes.
        (false, true) if !attributes && !matches!(name, "br" | "hr" | "wbr") => None,
        (false, true) => Some((length, Piece::Single(tag))),
        (false, false) => Some((length, Piece::Start(tag, 0))),
    }
}

fn mark<'a>(html: &str) -> Option<(usize, Piece<'a>)> {
    let rest = html.strip_prefix("<svg:")?;
    let length = "<svg:".len() + rest.find(|c: char| !c.is_ascii_digit() && c != ':')?;
    html[length..].starts_with('>').then(|| (length + 1, Piece::Mark(html[1..length].to_owned())))
}

/// Whether `html` starts with the tag `start`, whole or not.
fn starts_with_tag(html: &str, start: &str) -> bool {
    html.strip_prefix(start).is_some_and(|rest| rest.starts_with(['>', '/', ' ', '\t', '\n']))
}

fn is_one_of(names: &str, name: &str) -> bool {
    names.split(' ').any(|known| known == name)
}

/// What HTML does not know as an entity stays as it is.
pub fn decode(html: &str) -> String {
    let mut parts = html.split('&');
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let entity = part.split_once(';').map(|(name, rest)| (format!("&{name};"), rest));
        match entity.as_ref().map(|(entity, rest)| (unescape_with(entity, resolve_html5_entity), rest)) {
            Some((Ok(character), rest)) => text.extend([&*character, rest]),
            _ => text.extend(["&", part]),
        }
    }
    text
}

/// A tag that has no other half becomes text.
fn pair(pieces: &mut [Piece<'_>]) {
    let mut open = Vec::new();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for i in 0..pieces.len() {
        match &mut pieces[i] {
            Piece::Start(tag, _) => {
                *counts.entry(tag.name).or_default() += 1;
                open.push(i);
            }
            Piece::End(tag) if counts.get(tag.name).is_none_or(|count| *count == 0) => {
                pieces[i] = Piece::Text(take(&mut tag.source));
            }
            Piece::End(tag) => {
                let name = tag.name;
                while let Some(start) = open.pop() {
                    let Piece::Start(tag, length) = &mut pieces[start] else { continue };
                    *counts.entry(tag.name).or_default() -= 1;
                    if tag.name == name {
                        *length = i - start - 1;
                        break;
                    }
                    pieces[start] = Piece::Text(take(&mut tag.source));
                }
            }
            _ => {}
        }
    }
    for start in open {
        if let Piece::Start(tag, _) = &mut pieces[start] {
            pieces[start] = Piece::Text(take(&mut tag.source));
        }
    }
}

/// Where text goes.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// In a line, which cannot have blocks.
    Line,
    /// In a list without blank lines.
    Tight,
    Loose,
}

#[derive(Default)]
struct Content {
    blocks: Vec<Block>,
    /// What comes after the last block.
    line: Vec<Inline>,
    /// Text that follows starts on a new line.
    apart: bool,
}

impl Content {
    fn push(&mut self, inline: Inline) {
        self.settle();
        self.line.push(inline);
    }

    fn settle(&mut self) {
        if take(&mut self.apart) && !matches!(self.line.last(), None | Some(Inline::Break)) {
            self.line.push(Inline::Break);
        }
    }

    fn end_line(&mut self, place: Place) {
        self.apart = false;
        let line = take(&mut self.line);
        if line.is_empty() {
            return;
        }
        // Two plain lines in a row would be one.
        let plain = place == Place::Tight && !matches!(self.blocks.last(), Some(Block::Plain(_)));
        self.blocks.push(if plain { Block::Plain(line) } else { Block::Paragraph(line) });
    }
}

/// Where each line starts in the text that `cuts` were taken out of, from 1.
fn line_numbers(lines: &[&str], mark: &str, cuts: &[Cut]) -> Vec<usize> {
    let breaks = |part: &str| {
        let number = part.split(':').next().and_then(|number| number.parse::<usize>().ok());
        number.and_then(|number| cuts.get(number)).map_or(0, |cut| cut.source.matches('\n').count())
    };
    let next = |number: &mut usize, line: &&str| {
        let start = *number;
        *number += 1 + line.split(mark).skip(1).map(breaks).sum::<usize>();
        Some(start)
    };
    lines.iter().scan(1, next).collect()
}

/// What each reading of a text starts from.
struct Input<'s> {
    lines: Vec<&'s str>,
    /// Where each of `lines` starts in the text before `cut`, from 1.
    line_numbers: Vec<usize>,
    /// What the links into the text name.
    linked: HashSet<String>,
    /// As `free_mark` gives it.
    mark: String,
    /// As `free_sign` gives it. It also begins the URL of a link that is a mention.
    sign: String,
    cuts: Vec<Cut>,
    file: &'s dyn Fn(&str) -> Option<Vec<u8>>,
    draw: Draw<'s>,
    /// Of the images without a width.
    limits: Option<Images>,
    present: Option<Present<'s>>,
}

/// One reading of a text.
struct Parser<'s> {
    input: &'s Input<'s>,
    /// The labels of links whose definition was not read yet.
    references: HashSet<String>,
    targets: Targets,
    /// The targets that this reading found.
    found: Targets,
    /// As in `Parsed`.
    missing: BTreeSet<String>,
    headings: HashMap<String, usize>,
    slugs: Anchorizer,
    /// The numbers of the footnotes, and their names in this order.
    numbers: HashMap<String, usize>,
    names: Vec<String>,
    /// The cuts whose source is back in the text.
    restored: HashSet<usize>,
    /// The images in files and URLs, by path or URL. An error is what is lost instead.
    drawings: HashMap<String, Result<Rc<Drawing>, String>>,
    /// What `draw` made of each code block.
    drawn: HashMap<CodeBlock, Option<Result<Rc<Drawing>, String>>>,
    /// The names of the images of code blocks.
    diagrams: HashMap<String, CodeBlock>,
    images: Vec<Image>,
    /// The names of `images` by the hash of the content.
    image_names: HashMap<u64, String>,
    depth: usize,
    /// If so, what was read is not complete.
    too_deep: bool,
    /// What is lost since the last of `lost_of`.
    lost: Lost,
    /// For each block of the document so far.
    lost_of: Option<Vec<Lost>>,
}

impl<'s> Parser<'s> {
    fn new(input: &'s Input<'s>) -> Self {
        Parser {
            input,
            references: HashSet::new(),
            targets: Targets::new(),
            found: Targets::new(),
            missing: BTreeSet::new(),
            headings: HashMap::new(),
            slugs: Anchorizer::new(),
            numbers: HashMap::new(),
            names: Vec::new(),
            restored: HashSet::new(),
            drawings: HashMap::new(),
            drawn: HashMap::new(),
            diagrams: HashMap::new(),
            images: Vec::new(),
            image_names: HashMap::new(),
            depth: 0,
            too_deep: false,
            lost: Lost::default(),
            lost_of: None,
        }
    }

    /// The blocks, and what is lost of each.
    fn document(&mut self, root: Node<'_>) -> (Vec<Block>, Vec<Lost>) {
        self.lost_of = Some(Vec::new());
        let mut blocks = self.blocks(root, Place::Loose);
        let mut lost = self.lost_of.take().unwrap_or_default();
        if lost.len() < blocks.len() {
            lost.push(take(&mut self.lost));
        }
        lost.resize_with(blocks.len(), Lost::default);
        let mut definitions = HashMap::new();
        let mut unused = 0;
        for node in root.descendants() {
            if let NodeValue::FootnoteDefinition(definition) = &node.data().value {
                definitions.entry(definition.name.clone()).or_insert(node);
                unused += 1;
            }
        }
        let mut notes = Vec::new();
        // A note can refer to another one, so the names become more meanwhile.
        while let Some(note) = self.names.get(notes.len()).and_then(|name| definitions.get(name)) {
            notes.push(self.blocks(note, Place::Loose));
            unused -= 1;
        }
        for _ in 0..unused {
            self.lost.add("unused footnote");
        }
        if !notes.is_empty() {
            blocks.push(Block::Footnotes(notes));
            lost.push(take(&mut self.lost));
        }
        // Of what comes after the last block, or has none.
        let rest = take(&mut self.lost);
        match lost.last_mut() {
            Some(last) => last.extend(rest),
            None if !rest.is_empty() => lost.push(rest),
            None => {}
        }
        (blocks, lost)
    }

    fn blocks(&mut self, parent: Node<'_>, place: Place) -> Vec<Block> {
        let mut content = Content::default();
        self.read(&pieces(parent), place, &mut content);
        content.end_line(place);
        content.blocks
    }

    fn inlines(&mut self, parent: Node<'_>) -> Vec<Inline> {
        let mut content = Content::default();
        self.read(&pieces(parent), Place::Line, &mut content);
        content.line
    }

    fn read(&mut self, pieces: &[Piece<'_>], place: Place, content: &mut Content) {
        if self.depth == LEVELS {
            self.too_deep = true;
            return;
        }
        self.depth += 1;
        let mut rest = pieces;
        while let Some((piece, after)) = rest.split_first() {
            rest = after;
            if let Piece::Single(tag) | Piece::Start(tag, _) | Piece::End(tag) = piece
                && is_one_of(LINES, tag.name)
            {
                content.apart = true;
            }
            match piece {
                Piece::Node(node) if place == Place::Line => self.inline(node, content),
                Piece::Node(node) => {
                    content.end_line(place);
                    self.block(node, place, content);
                }
                Piece::Text(text) => self.html_text(text, content),
                Piece::Lost(what) => self.lost.add(what),
                Piece::Mark(mark) => match self.cut(mark) {
                    Some(drawing) => self.cut_out(drawing, content),
                    None => self.html_text(&format!("<{mark}>"), content),
                },
                Piece::Single(tag) if tag.name == "br" => {
                    self.attributes(tag);
                    content.push(Inline::Break);
                }
                Piece::Single(tag) if tag.name == "img" => self.html_image(tag, content),
                Piece::Single(tag) => self.lost.add(&format!("<{}>", tag.name)),
                Piece::Start(tag, length) => {
                    if self.element(tag, &after[..*length], place, content) {
                        rest = &after[length + 1..];
                    }
                }
                Piece::End(_) => {}
                Piece::Edge if place == Place::Line => content.apart = true,
                Piece::Edge => content.end_line(place),
            }
            if self.depth == 1
                && let Some(lost) = self.lost_of.as_mut().filter(|lost| lost.len() < content.blocks.len())
            {
                lost.push(take(&mut self.lost));
                lost.resize_with(content.blocks.len(), Lost::default);
            }
        }
        self.depth -= 1;
    }

    /// Whether this took what is inside. If not, only the tags are lost.
    fn element(&mut self, tag: &Tag, inside: &[Piece<'_>], place: Place, content: &mut Content) -> bool {
        let lost = format!("<{}>", tag.name);
        let style = match tag.name {
            "b" | "strong" => Some(Style::Strong),
            "i" | "em" => Some(Style::Emphasis),
            "s" | "strike" | "del" => Some(Style::Deleted),
            "u" | "ins" => Some(Style::Underlined),
            "sub" => Some(Style::Subscript),
            "sup" => Some(Style::Superscript),
            "small" => Some(Style::Small),
            "mark" => Some(Style::Marked),
            "code" | "kbd" | "samp" | "tt" => None,
            "details" if place != Place::Line => {
                self.attributes(tag);
                content.end_line(place);
                self.details(inside, content);
                return true;
            }
            "script" | "style" | "iframe" => {
                self.lost.add(&lost);
                return true;
            }
            _ => {
                self.lost.add(&lost);
                return false;
            }
        };
        content.settle();
        let (blocks, start) = (content.blocks.len(), content.line.len());
        self.read(inside, place, content);
        if content.blocks.len() > blocks {
            self.lost.add(&lost);
            return true;
        }
        let line = content.line.split_off(start);
        match style {
            _ if line.is_empty() => {}
            Some(style) => content.line.push(Inline::Styled(style, line)),
            None if line.iter().all(|inline| {
                matches!(inline, Inline::Text(_) | Inline::Code(_) | Inline::Mention(_) | Inline::Macro(_))
            }) =>
            {
                content.line.push(Inline::Code(plain(&line)))
            }
            None => {
                self.lost.add(&lost);
                content.line.extend(line);
                return true;
            }
        }
        self.attributes(tag);
        true
    }

    fn details(&mut self, inside: &[Piece<'_>], content: &mut Content) {
        let blank = |piece: &&Piece<'_>| matches!(piece, Piece::Text(text) if text.trim().is_empty());
        let mut body = &inside[inside.iter().take_while(blank).count()..];
        if let [Piece::Start(tag, length), after @ ..] = body
            && tag.name == "summary"
            && !after[..*length].iter().any(|piece| matches!(piece, Piece::Node(_)))
        {
            self.attributes(tag);
            self.read(&after[..*length], Place::Line, content);
            body = &after[length + 1..];
        }
        let title = take(&mut content.line);
        let start = content.blocks.len();
        self.read(body, Place::Loose, content);
        content.end_line(Place::Loose);
        let body = content.blocks.split_off(start);
        content.blocks.push(Block::Callout { kind: Kind::Expand, title, body });
    }

    fn attributes(&mut self, tag: &Tag) {
        if tag.attributes {
            self.lost.add("HTML attribute");
        }
    }

    /// The same image as `![alt](src "title")`. Without a source the tag is text.
    fn html_image(&mut self, tag: &Tag, content: &mut Content) {
        let source = tag.source.strip_suffix('>').unwrap_or(&tag.source);
        let mut known: HashMap<String, String> = HashMap::new();
        let mut other = false;
        for attribute in Attributes::html(source, "<img".len()).with_checks(false) {
            let Ok(attribute) = attribute else {
                known.clear();
                break;
            };
            let name = attribute.key.as_ref().to_ascii_lowercase();
            if is_one_of("src alt title width height", &name) {
                known.entry(name).or_insert_with(|| decode(&attribute.value));
            } else {
                other |= name != "/";
            }
        }
        if known.get("src").is_none_or(|url| url.trim().is_empty()) {
            self.lost.add("<img>");
            return self.html_text(&tag.source, content);
        }
        let mut value = |name| self.clean(&known.remove(name).unwrap_or_default()).replace('\n', " ");
        let (url, alt, title) = (value("src"), value("alt"), value("title"));
        let width = known.get("width").and_then(|width| pixels(width));
        // The servers keep the proportions of an image, so a height adds nothing to a width.
        if other || (width.is_none() && !known.is_empty()) {
            self.lost.add("HTML attribute");
        }
        self.picture(url.trim(), alt, title, width, content);
    }

    fn html_text(&mut self, text: &str, content: &mut Content) {
        for (i, line) in text.split('\n').enumerate() {
            content.apart |= i > 0;
            let starts = content.apart || content.line.is_empty();
            let line = self.clean(if starts { line.trim_start_matches([' ', '\t']) } else { line });
            // The parser finds no labels in a block of HTML.
            let mut done = 0;
            for (start, label) in labels(&line) {
                if let Some(label) = label {
                    self.text(&line[done..start], content);
                    meant(label).into_iter().for_each(|inline| content.push(inline));
                    done = start + "[]".len() + label.len();
                } else if let Some(name) = macro_name(&line[start + 1..]) {
                    self.lost.add(&format!("macro {name}"));
                }
            }
            self.text(&line[done..], content);
        }
    }

    fn block(&mut self, node: Node<'_>, place: Place, content: &mut Content) {
        let block = match &node.data().value {
            NodeValue::Paragraph => {
                content.line = self.inlines(node);
                return content.end_line(place);
            }
            NodeValue::Heading(heading) => {
                let line = self.inlines(node);
                if line.is_empty() {
                    return;
                }
                self.heading(plain(&line).trim());
                Block::Heading(heading.level, line)
            }
            NodeValue::CodeBlock(code) => match self.code(code, node.data().sourcepos.start.line) {
                Ok((drawing, block)) => {
                    self.cut_out(&drawing, content);
                    self.diagrams.extend(self.image_names.get(&drawing.hash).map(|name| (name.clone(), block)));
                    return content.end_line(Place::Loose);
                }
                Err(block) => block,
            },
            NodeValue::BlockQuote => Block::Quote(self.blocks(node, Place::Loose)),
            NodeValue::Callout(callout) => self.callout(node, callout),
            NodeValue::List(list) => return content.blocks.extend(self.list(node, list)),
            NodeValue::Table(table) => self.table(node, table),
            NodeValue::ThematicBreak(_) => Block::Rule,
            NodeValue::LinkReferenceDefinition(definition) => {
                // Of several with one label, the links use the first.
                if !self.references.remove(&definition.normalized_label) {
                    self.lost.add("unused link definition");
                }
                return;
            }
            // `callout` and `document` read these.
            NodeValue::CalloutTitle | NodeValue::FootnoteDefinition(_) => return,
            other => {
                self.lost.add(other.xml_node_name());
                return self.read(&pieces(node), place, content);
            }
        };
        content.blocks.push(block);
    }

    fn heading(&mut self, text: &str) {
        let earlier = self.headings.entry(text.to_owned()).or_default();
        for name in [self.slugs.anchorize(text), text.to_owned()] {
            self.found.entry(name).or_insert_with(|| Goal::Heading { text: text.to_owned(), earlier: *earlier });
        }
        *earlier += 1;
    }

    /// Whether a paragraph is the image of a code block, which is no line of text.
    fn is_diagram(&self, line: &[Inline]) -> bool {
        matches!(line, [Inline::Image { from: Source::Attachment(name), .. }] if self.diagrams.contains_key(name))
    }

    /// The image of a code block that starts at `line`, or else the block.
    fn code(&mut self, code: &NodeCodeBlock, line: usize) -> Result<(Rc<Drawing>, CodeBlock), Block> {
        let block = CodeBlock { info: self.clean(&code.info).trim().to_owned(), text: self.clean(&code.literal) };
        let language = block.language().to_owned();
        if language.len() < block.info.len() {
            self.lost.add("code block option");
        }
        let drawn = self.drawn.get(&block).cloned().unwrap_or_else(|| {
            let drawing = |svg: String| Drawing::of_code(&svg, &block, &stem(&language)).map(Rc::new);
            let attached =
                self.input.present.and_then(|present| present.diagrams.iter().find(|(known, _)| *known == block));
            let drawn = match attached {
                Some((_, drawing)) => Some(Ok(Rc::clone(drawing))),
                None => {
                    let drawn = (self.input.draw)(&block);
                    drawn.map(|svg| drawing(svg?).ok_or_else(|| "broken SVG".to_owned()))
                }
            };
            self.drawn.insert(block.clone(), drawn.clone());
            drawn
        });
        match drawn {
            Some(Ok(drawing)) => return Ok((drawing, block)),
            Some(Err(problem)) => {
                let line = self.input.line_numbers.get(line - 1).copied().unwrap_or_default();
                self.lost.add(&format!("{language} block at line {line} not drawn: {problem}"));
            }
            None => {}
        }
        let text = block.text.strip_suffix('\n').unwrap_or(&block.text).to_owned();
        Err(Block::Code { language: (!language.is_empty()).then_some(language), text })
    }

    fn callout(&mut self, node: Node<'_>, callout: &NodeCallout) -> Block {
        let start = node.data().sourcepos.start;
        let source =
            self.input.lines.get(start.line - 1).and_then(|line| line.get(start.column - 1..)).unwrap_or_default();
        let source = source.trim_start_matches(['>', ' ']);
        let end = source.find(']').map_or(0, |end| end + 1) + usize::from(callout.fold != CalloutFold::None);
        let (sign, after) = source.split_at_checked(end).unwrap_or((source, ""));

        let is_title = |node: &Node<'_>| matches!(node.data().value, NodeValue::CalloutTitle);
        let mut body = Vec::new();
        let mut title = Vec::new();
        if let Some(node) = node.first_child().filter(is_title) {
            body = self.blocks(node, Place::Loose);
            if let [Block::Paragraph(line)] = &mut body[..]
                && !self.is_diagram(line)
            {
                title = take(line);
                body.clear();
            }
        } else if !after.trim().is_empty() {
            // The parser drops a title like `[a]: b` as the definition of a link.
            title.push(Inline::Text(self.clean(after.trim())));
        }
        let kind = match callout.callout_type.as_str() {
            "info" => Some(Kind::Note),
            name => Kind::of_name(name),
        };
        let Some(kind) = kind else {
            let mut line = vec![Inline::Text(self.clean(sign))];
            if !title.is_empty() {
                line.push(Inline::Text(" ".to_owned()));
                line.append(&mut title);
            }
            let below = node.children().find(|node| !is_title(node)).map(|node| node.data().sourcepos.start.line);
            let mut inside = self.blocks(node, Place::Loose);
            if let Some(Block::Paragraph(first)) = inside.first_mut()
                && body.is_empty()
                && below == Some(start.line + 1)
                && !self.is_diagram(first)
            {
                line.push(Inline::Break);
                line.append(first);
                inside.remove(0);
            }
            body.insert(0, Block::Paragraph(line));
            body.extend(inside);
            return Block::Quote(body);
        };
        // The macro `expand` is closed at first.
        if callout.fold != CalloutFold::None && (kind, callout.fold) != (Kind::Expand, CalloutFold::Collapsed) {
            self.lost.add("callout fold");
        }
        if callout.metadata.as_ref().is_some_and(|metadata| !metadata.trim().is_empty()) {
            self.lost.add("callout metadata");
        }
        body.extend(self.blocks(node, Place::Loose));
        Block::Callout { kind, title, body }
    }

    /// The servers have lists of tasks and lists of other items, but none of both. Each run of one kind is a list of its own.
    fn list(&mut self, node: Node<'_>, list: &NodeList) -> Vec<Block> {
        let ordered = list.list_type == ListType::Ordered;
        if ordered && list.start != 1 {
            self.lost.add("list start number");
        }
        let done_of = |item: Node<'_>| match &item.data().value {
            NodeValue::TaskItem(task) => Some(task.symbol.is_some()),
            _ => None,
        };
        let mut lists = Vec::new();
        for item in node.children() {
            let mut done = done_of(item);
            // A list with one paragraph has no place for the blank line that makes it loose.
            let mut around = item.previous_sibling().into_iter().chain(item.next_sibling());
            let is_alone = !ordered && around.all(|other| done_of(other).is_some() != done.is_some());
            let tight = list.tight || is_alone && item.children().count() == 1;
            let mut body = self.blocks(item, if tight { Place::Tight } else { Place::Loose });
            if let Some(done) = done.take_if(|_| ordered) {
                self.lost.add("checkbox");
                let sign = Inline::Text(if done { "☑ " } else { "☐ " }.to_owned());
                match body.first_mut() {
                    Some(Block::Paragraph(line) | Block::Plain(line)) if !self.is_diagram(line) => line.insert(0, sign),
                    _ => body.insert(0, Block::Plain(vec![sign])),
                }
            }
            match (done, lists.last_mut()) {
                (Some(done), Some(Block::Tasks(tasks))) => tasks.push(Task { done, body }),
                (Some(done), _) => lists.push(Block::Tasks(vec![Task { done, body }])),
                (None, Some(Block::List { items, .. })) => items.push(body),
                (None, _) => lists.push(Block::List { ordered, items: vec![body] }),
            }
        }
        if lists.len() > 1 {
            self.lost.add("list with checkboxes and other items");
        }
        lists
    }

    fn table(&mut self, node: Node<'_>, table: &NodeTable) -> Block {
        let columns = table.alignments.iter().map(|alignment| match alignment {
            TableAlignment::None => None,
            TableAlignment::Left => Some(Align::Left),
            TableAlignment::Center => Some(Align::Center),
            TableAlignment::Right => Some(Align::Right),
        });
        let columns: Vec<_> = columns.collect();
        let mut rows = node.children().map(|row| {
            for _ in columns.len()..self.cells(row) {
                self.lost.add("table cell");
            }
            row.children().map(|cell| self.inlines(cell)).collect::<Vec<Cell>>()
        });
        let header = rows.next().filter(|header| header.iter().any(|cell| !cell.is_empty()));
        let rows = rows.collect();
        Block::Table { columns, header, rows }
    }

    /// How many cells the text has for a row. The parser drops those that have no column.
    fn cells(&self, row: Node<'_>) -> usize {
        let place = row.data().sourcepos;
        let line = self.input.lines.get(place.start.line - 1).map_or("", |line| line.trim_end()).as_bytes();
        let line = line.get(place.start.column - 1..).unwrap_or_default();
        // A backslash escapes the next character only, so the `|` in `\\|` ends a cell.
        let (mut pipes, mut is_pipe, mut is_escaped) = (0, false, false);
        for byte in line {
            is_pipe = *byte == b'|' && !is_escaped;
            is_escaped = *byte == b'\\' && !is_escaped;
            pipes += usize::from(is_pipe);
        }
        let first = usize::from(line.starts_with(b"|"));
        if line.len() > 1 && is_pipe { pipes - first } else { pipes - first + 1 }
    }

    fn inline(&mut self, node: Node<'_>, content: &mut Content) {
        match &node.data().value {
            NodeValue::Text(text) => self.text(text, content),
            NodeValue::Code(code) => content.push(Inline::Code(self.clean(&code.literal))),
            // The tag `<br>` at the end of a line is the same break.
            NodeValue::SoftBreak if matches!(content.line.last(), Some(Inline::Break)) => {}
            NodeValue::SoftBreak | NodeValue::LineBreak => content.push(Inline::Break),
            NodeValue::Strong(_) => content.push(Inline::Styled(Style::Strong, self.inlines(node))),
            NodeValue::Emph(_) => content.push(Inline::Styled(Style::Emphasis, self.inlines(node))),
            NodeValue::Strikethrough(_) => content.push(Inline::Styled(Style::Deleted, self.inlines(node))),
            NodeValue::Subscript => {
                content.push(Inline::Text("~".to_owned()));
                self.read(&pieces(node), Place::Line, content);
                content.push(Inline::Text("~".to_owned()));
            }
            value @ (NodeValue::Link(link) | NodeValue::Image(link))
                if let Some(label) = link.url.strip_prefix(&self.input.sign) =>
            {
                if matches!(value, NodeValue::Image(_)) {
                    content.push(Inline::Text("!".to_owned()));
                }
                meant(&self.clean(label)).into_iter().for_each(|inline| content.push(inline));
            }
            NodeValue::Link(link) | NodeValue::Image(link) if let Some(drawing) = self.cut(&link.url) => {
                // `[a](<svg></svg>)` became a link only by the cut.
                if !in_angle_brackets(node, link) {
                    self.read(&pieces(node), Place::Line, content);
                    if !link.title.is_empty() {
                        self.lost.add("link title");
                    }
                }
                self.cut_out(drawing, content);
            }
            NodeValue::Link(link) => self.link(node, link, content),
            NodeValue::Image(link) => self.image(node, link, content),
            NodeValue::FootnoteReference(reference) => {
                let next = self.names.len() + 1;
                let number = *self.numbers.entry(reference.name.clone()).or_insert(next);
                if number == next {
                    self.names.push(reference.name.clone());
                }
                content.push(Inline::Footnote { number, first: number == next });
            }
            other => {
                self.lost.add(other.xml_node_name());
                self.read(&pieces(node), Place::Line, content);
            }
        }
    }

    fn link(&mut self, node: Node<'_>, link: &NodeLink, content: &mut Content) {
        let mut line = self.inlines(node);
        let mut url = self.clean(&link.url);
        // A bare address takes all letters behind it, but a port ends where its digits do.
        let mut rest = String::new();
        if let [Inline::Text(shown)] = &mut line[..]
            && let Some(end) = port_end(&url)
            && shown.ends_with(&url[end..])
        {
            rest = url.split_off(end);
            shown.truncate(shown.len() - rest.len());
        }
        match self.target(&url) {
            Ok((to, name)) => {
                let line = if line.is_empty() { vec![Inline::Text(name)] } else { self.unlinked(line) };
                content.push(Inline::Link { to, title: self.clean(&link.title), content: line });
                if !rest.is_empty() {
                    content.push(Inline::Text(rest));
                }
            }
            // `<std::string>` is a link by the rules of Markdown.
            Err(_) if in_angle_brackets(node, link) => {
                content.push(Inline::Text("<".to_owned()));
                content.line.extend(line);
                content.push(Inline::Text(">".to_owned()));
            }
            Err(problem) => {
                self.lost.add(&problem);
                line.into_iter().for_each(|inline| content.push(inline));
            }
        }
    }

    /// The text of a link without the links in it. Markdown has only addresses in angle brackets there.
    fn unlinked(&mut self, line: Vec<Inline>) -> Vec<Inline> {
        let mut found = Vec::new();
        for inline in line {
            match inline {
                Inline::Link { content, .. } => {
                    self.lost.add("link in a link");
                    found.extend(content);
                }
                Inline::Mention(name) => {
                    self.lost.add("mention in a link");
                    found.push(Inline::Text(format!("[~{name}]")));
                }
                Inline::Macro(shown) => {
                    self.lost.add(&format!("macro {}", shown.name));
                    found.push(Inline::Text(shown.to_string()));
                }
                Inline::Styled(style, line) => found.push(Inline::Styled(style, self.unlinked(line))),
                inline => found.push(inline),
            }
        }
        found
    }

    /// With what a link shows that has no text of its own. An error is what is lost with the link.
    fn target(&mut self, url: &str) -> Result<(Target, String), String> {
        if let Some(name) = url.strip_prefix('#') {
            return self.place(name);
        }
        if let Some(name) = self.attachment(url) {
            return Ok((Target::Attachment(name.clone()), name));
        }
        match scheme(url) {
            Some(scheme) if SCHEMES.contains(&scheme.as_str()) => {
                let url = url.replace(char::is_whitespace, "%20");
                Ok((Target::Url(url.clone()), url))
            }
            Some(scheme) => Err(format!("link {scheme}:")),
            None => Err("relative link".to_owned()),
        }
    }

    /// As `target`, for what a link has after `#`.
    fn place(&mut self, raw: &str) -> Result<(Target, String), String> {
        // Browsers and tools for tables of contents write a heading of other letters than ASCII as `#%EC%84%A4`.
        let decoded = String::from_utf8(percent_decoded(raw)).unwrap_or_default();
        let name = if self.targets.contains_key(raw) { raw } else { &decoded };
        // Confluence finds a heading or an anchor by its text without the white space.
        let without_space = |text: &str| text.split_whitespace().collect::<String>();
        let find = |targets: &Targets| {
            let is_alike = |(text, _): &(&String, _)| without_space(text) == without_space(name);
            let alike = || targets.iter().filter(is_alike).min_by_key(|(text, _)| *text).map(|(_, goal)| goal);
            let alike = || self.input.present.and_then(|_| alike());
            targets.get(name).or_else(alike).cloned()
        };
        let to = |goal: Goal| match goal {
            Goal::Heading { text, earlier } => (Target::Heading { text: text.clone(), earlier }, text),
            Goal::Anchor => (Target::Anchor(name.to_owned()), name.to_owned()),
        };
        let old = self.input.present.and_then(|present| present.old);
        let went_nowhere = old.is_some_and(|old| old.missing.contains(raw));
        let is_itself = self.input.present.is_some_and(|present| present.old.is_none());
        let known = find(&self.targets);
        let is_missing = known.is_none();
        let goes_there = |goal: &Goal| match goal {
            Goal::Heading { text, earlier } => *earlier == 0 && without_space(text) == without_space(raw),
            Goal::Anchor => true,
        };
        // A link that went nowhere stays as it is, also if there is now what it names.
        if let Some(goal) = known.filter(|goal| !went_nowhere || !goes_there(goal)) {
            return Ok(to(goal));
        }
        if went_nowhere || is_itself {
            if is_missing {
                self.missing.insert(raw.to_owned());
            }
            return Ok((Target::Anchor(raw.to_owned()), raw.to_owned()));
        }
        let goal = old.and_then(|old| find(&old.targets)).ok_or("link to a missing heading")?;
        self.missing.insert(name.to_owned());
        Ok(to(goal))
    }

    fn image(&mut self, node: Node<'_>, link: &NodeLink, content: &mut Content) {
        let alt = self.alt(node);
        let (alt, width) = size(&alt);
        let (url, title) = (self.clean(&link.url), self.clean(&link.title));
        self.picture(&url, alt.to_owned(), title, width, content);
    }

    fn picture(&mut self, url: &str, alt: String, title: String, mut width: Option<u32>, content: &mut Content) {
        if let Some(name) = self.attached_as(url) {
            return content.push(Inline::Image { from: Source::Attachment(name), alt, title, width });
        }
        let from = match (self.drawing(url), self.attachment(url), scheme(url).as_deref()) {
            (Some(Ok(drawing)), ..) => {
                width = width.or(drawing.width(self.input.limits));
                Source::Attachment(self.attach(&drawing))
            }
            (_, Some(name), _) => Source::Attachment(name),
            (_, _, Some("http" | "https")) => Source::Url(url.replace(char::is_whitespace, "%20")),
            (drawing, _, scheme) => {
                self.lost.add(&match (drawing, scheme) {
                    (Some(Err(problem)), _) => problem,
                    (_, Some("data")) => "data image".to_owned(),
                    (_, Some(scheme)) => format!("image {scheme}:"),
                    (_, None) => format!("image {url} left out"),
                });
                if !alt.is_empty() {
                    content.push(Inline::Text(alt));
                }
                return;
            }
        };
        content.push(Inline::Image { from, alt, title, width });
    }

    /// The attachment that a path stands for in a saved text. A file that has changed since is another image.
    fn attached_as(&self, url: &str) -> Option<String> {
        let present = self.input.present?;
        let path = image_path(url).filter(|path| present.names.contains(path))?;
        (self.input.file)(&path).is_none_or(|content| (present.is_same)(&path, &content)).then_some(path)
    }

    /// The image that `url` has or names. `None` is a URL of another kind.
    fn drawing(&mut self, url: &str) -> Option<Result<Rc<Drawing>, String>> {
        let path = image_path(url);
        let key = path.as_deref().unwrap_or(url);
        if let Some(drawing) = self.drawings.get(key) {
            return Some(drawing.clone());
        }
        let drawing = match &path {
            Some(path) => match (self.input.file)(path) {
                Some(content) => {
                    let lower = path.to_ascii_lowercase();
                    let is_drawio = lower.ends_with(".drawio.svg") || lower.ends_with(".drawio.png");
                    // `stem` takes only the last ending off.
                    let stem = stem(if is_drawio { &path[..path.len() - ".svg".len()] } else { path });
                    let mut drawing = Drawing::from_file(&content, &stem);
                    // draw.io and its extensions know a file with a diagram inside by this end of the name.
                    if is_drawio
                        && let Some(Drawing { name, media_type: "image/svg+xml" | "image/png", .. }) = &mut drawing
                    {
                        *name = name.replace('.', ".drawio.");
                    }
                    drawing.ok_or_else(|| format!("image {path} not readable as an image"))
                }
                None => Err(format!("image {path} not found or not readable")),
            },
            None => Drawing::from_data(url)?.ok_or_else(|| "broken SVG".to_owned()),
        };
        let drawing = drawing.map(Rc::new);
        self.drawings.insert(key.to_owned(), drawing.clone());
        Some(drawing)
    }

    /// The name of the image as an attachment.
    fn attach(&mut self, drawing: &Drawing) -> String {
        for what in &drawing.lost {
            self.lost.add(what);
        }
        let is_attached = |present: Present<'_>| present.diagrams.iter().any(|(_, known)| known.name == drawing.name);
        if self.input.present.is_some_and(is_attached) {
            self.image_names.insert(drawing.hash, drawing.name.clone());
            return drawing.name.clone();
        }
        let images = &mut self.images;
        let name = self.image_names.entry(drawing.hash).or_insert_with(|| {
            let Drawing { name, media_type, content, .. } = drawing;
            images.push(Image { name: name.clone(), media_type: (*media_type).into(), content: content.clone() });
            drawing.name.clone()
        });
        name.clone()
    }

    /// The SVG that `cut` took from where `mark` is.
    fn cut(&self, mark: &str) -> Option<&'s Drawing> {
        let number: usize = mark.strip_prefix(&self.input.mark)?.strip_suffix(':')?.parse().ok()?;
        self.input.cuts.get(number).map(|cut| &cut.drawing)
    }

    fn cut_out(&mut self, drawing: &Drawing, content: &mut Content) {
        let (alt, width) = (self.clean(&drawing.title), drawing.width(self.input.limits));
        let from = Source::Attachment(self.attach(drawing));
        content.push(Inline::Image { from, alt, title: String::new(), width });
    }

    /// Undoes `cut` in what is no HTML without it, like code.
    ///
    /// The source of an SVG comes back once at most, as the text can have the mark as `svg&#58;0:0:` many times.
    fn restore(&mut self, text: &str) -> String {
        let mut parts = text.split(&self.input.mark);
        let mut restored = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let cut = part.split_once(':').and_then(|(number, rest)| {
                let number = number.parse().ok().filter(|number| !self.restored.contains(number))?;
                Some((number, self.input.cuts.get(number)?, rest))
            });
            match cut {
                Some((number, cut, mut rest)) => {
                    if let Some(after) = rest.strip_prefix('>').filter(|_| restored.ends_with('<')) {
                        restored.pop();
                        rest = after;
                    }
                    restored.extend([&cut.source, rest]);
                    self.restored.insert(number);
                }
                None => restored.extend([&self.input.mark, part]),
            }
        }
        restored
    }

    /// The text that stands for an image, where footnotes and tags are no more than text.
    fn alt(&mut self, image: Node<'_>) -> String {
        let mut alt = String::new();
        for edge in image.traverse() {
            match edge {
                NodeEdge::Start(node) => match &node.data().value {
                    NodeValue::Text(text) => alt += text,
                    NodeValue::HtmlInline(html) => alt += html,
                    NodeValue::Code(code) => alt += &code.literal,
                    NodeValue::SoftBreak | NodeValue::LineBreak => alt.push(' '),
                    NodeValue::FootnoteReference(reference) => alt += &format!("[^{}]", reference.name),
                    NodeValue::Subscript => alt.push('~'),
                    value @ (NodeValue::Link(link) | NodeValue::Image(link))
                        if let Some(label) = link.url.strip_prefix(&self.input.sign) =>
                    {
                        alt += if matches!(value, NodeValue::Image(_)) { "!" } else { "" };
                        alt.extend(meant(label).map(|inline| plain(&[inline])));
                    }
                    _ => {}
                },
                NodeEdge::End(node) if matches!(node.data().value, NodeValue::Subscript) => alt.push('~'),
                NodeEdge::End(_) => {}
            }
        }
        self.clean(&alt).replace('\n', " ")
    }

    /// The name of an attachment. What is new has none yet, so the file is missing there.
    fn attachment(&mut self, url: &str) -> Option<String> {
        let name = attachment(url)?.replace('\n', " ");
        if self.input.present.is_none_or(|present| !present.names.contains(&name)) {
            self.lost.add(&format!("attachment {name}"));
        }
        Some(name)
    }

    /// `{#name}` is how the reader of page bodies writes an anchor.
    fn text(&mut self, text: &str, content: &mut Content) {
        for label in text.split(&format!("[{}", self.input.sign)).skip(1) {
            match macro_name(label) {
                Some(name) => self.lost.add(&format!("macro {name}")),
                None if label.starts_with('~') => self.lost.add("mention in a link"),
                None => {}
            }
        }
        let text = self.clean(text).replace('\n', " ");
        let mut parts = text.split("{#");
        let mut line = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            match part.split_once('}').filter(|(name, _)| self.input.linked.contains(*name)) {
                Some((name, rest)) => {
                    if !line.is_empty() {
                        content.push(Inline::Text(line));
                    }
                    content.push(Inline::Anchor(name.to_owned()));
                    self.found.insert(name.to_owned(), Goal::Anchor);
                    line = rest.to_owned();
                }
                None => line.extend(["{#", part]),
            }
        }
        if !line.is_empty() {
            content.push(Inline::Text(line));
        }
    }

    /// Leaves out what XML cannot have, which an entity like `&#8;` can bring in, and the marks of `cut` and `mark_labels`.
    fn clean(&mut self, text: &str) -> String {
        let restored;
        let mut text = text;
        if !self.input.cuts.is_empty() && text.contains(&self.input.mark) {
            restored = self.restore(text);
            text = &restored;
        }
        let bad = |c: char| {
            (c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\u{7f}')) || matches!(c, '\u{fffe}' | '\u{ffff}')
        };
        for _ in text.chars().filter(|c| bad(*c)) {
            self.lost.add("control character");
        }
        let (bracket, end) = (format!("{0}{0}\\", self.input.sign), format!("\\{}", self.input.sign));
        text.replace(bad, "").replace(&bracket, "").replace(&end, "").replace(&self.input.sign, "")
    }
}

/// Splits off the size that Obsidian has in the text of an image: `text|300`, `text|300x200` or only `300`.
pub fn size(alt: &str) -> (&str, Option<u32>) {
    let (text, size) = alt.rsplit_once('|').unwrap_or(("", alt));
    let (width, height) = size.split_once('x').unwrap_or((size, "0"));
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    match pixels(width).filter(|_| is_number(width) && is_number(height)) {
        Some(width) => (text, Some(width)),
        None => (alt, None),
    }
}

/// The path in the URL of an image file, if it is relative. After the decoding, as `%2F` is a `/` for the file system.
fn image_path(url: &str) -> Option<String> {
    let path = String::from_utf8(percent_decoded(url.split(['#', '?']).next()?)).ok()?;
    let is_drive = |name: &str| name.len() == 1 && name.starts_with(|c: char| c.is_ascii_alphabetic());
    let is_absolute = path.starts_with(['/', '\\'])
        || path.split_once(':').is_some_and(|(start, _)| is_drive(start) || is_scheme(start));
    (has_image_ending(&path) && !is_absolute).then_some(path)
}

/// The name of an image file without its extension, with only such characters as `is_in_stem` allows.
///
/// Without the hash that `Drawing` has at the end of its name, so that a name does not grow each time a text is written.
fn stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem = stem.rsplit_once('-').filter(|(_, end)| is_hash(end)).map_or(stem, |(start, _)| start).chars();
    let stem: String = stem.map(|c| if is_in_stem(c) { c } else { '-' }).collect();
    if stem.is_empty() { "image".to_owned() } else { stem }
}

fn scheme(url: &str) -> Option<String> {
    url.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase()).filter(|scheme| is_scheme(scheme))
}

/// Where the port of an address ends that has letters of a language behind it.
fn port_end(url: &str) -> Option<usize> {
    // With another scheme there is no link, and all of the address stays text.
    scheme(url).filter(|scheme| SCHEMES.contains(&scheme.as_str()))?;
    let start = url.find("://")? + 3;
    let host = url[start..].split(['/', '?', '#']).next()?;
    let (_, port) = host.rsplit_once(':')?;
    let rest = port.trim_start_matches(|c: char| c.is_ascii_digit());
    // The colon can also be in a password or an IPv6 address.
    let is_text = rest.len() < port.len() && !rest.is_ascii() && !rest.contains(['@', ']']);
    is_text.then_some(start + host.len() - rest.len())
}

/// A single letter is the drive of a Windows path.
fn is_scheme(name: &str) -> bool {
    name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

fn in_angle_brackets(node: Node<'_>, link: &NodeLink) -> bool {
    let (place, text) = (node.data().sourcepos, node.first_child().map(|text| text.data().sourcepos));
    link.reference.is_none()
        && text.is_some_and(|text| place.end.line == text.end.line && place.end.column == text.end.column + 1)
}
