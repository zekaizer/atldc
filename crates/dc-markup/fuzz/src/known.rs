//! Bodies that the converters are known to change. The checks leave these out, and only these.
//!
//! Each is a problem of the converters: whoever solves one takes it out here.

use dc_markup::{Macros, markdown_to_storage};
use quick_xml::escape::resolve_html5_entity;

use crate::THEME;
use crate::tree::{Element, Node};

/// Whether something in the body is known to change.
pub fn changes(nodes: &[Node]) -> bool {
    let mut lines = String::new();
    add_lines(nodes, &mut lines);
    // White space around the name of a footnote is no part of it. It can be a line break.
    let is_note = |rest: &str| rest.split_once(']').is_some_and(|(name, _)| name.trim() != name);
    is_out_of_order(nodes)
        || lines.split("[^").skip(1).any(is_note)
        || lines.lines().any(has_known_text)
        || nodes.iter().any(is_known)
}

/// Whether the text refers to the footnotes in another order than that of their numbers. The title of `expand` can be the
/// first to refer to one, and has only text.
fn is_out_of_order(nodes: &[Node]) -> bool {
    fn add(node: &Node, numbers: &mut Vec<usize>) {
        let Node::Element(element) = node else { return };
        if element.attribute("ac:name") == "anchor" {
            numbers.extend(element.text().strip_prefix("fnref-").and_then(|number| number.parse::<usize>().ok()));
        }
        element.children.iter().for_each(|node| add(node, numbers));
    }
    let mut numbers = Vec::new();
    nodes.iter().for_each(|node| add(node, &mut numbers));
    !numbers.is_sorted()
}

/// The text of a body, with a line break around each thing that is no format.
fn add_lines(nodes: &[Node], lines: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => lines.push_str(&text.replace(['\n', '\r'], " ")),
            Node::Element(element) if is_block(element) || element.name == "br" => {
                lines.push('\n');
                add_lines(&element.children, lines);
                lines.push('\n');
            }
            Node::Element(element) => add_lines(&element.children, lines),
        }
    }
}

fn has_known_text(line: &str) -> bool {
    // This is a link also without a name before the `@`.
    let is_mail = line.contains("mailto:@");
    // The parser takes no longer run for the start of code.
    let has_long_run = line.contains(&"`".repeat(80));
    // A backslash does not end an address without a scheme.
    let has_address =
        line.split_whitespace().any(|word| word.split_once("www.").is_some_and(|(_, host)| host.contains('\\')));
    // Letters in circles and squares are letters for this crate, but signs for the parser.
    let has_sign = line.contains(|c| matches!(c, 'Ⓐ'..='ⓩ' | '\u{1f130}'..='\u{1f189}'));
    is_mail || has_address || has_long_run || has_unknown_entity(line) || has_sign && line.contains('_')
}

fn is_known(node: &Node) -> bool {
    let Node::Element(element) = node else { return false };
    let is_known_here = match element.name.as_str() {
        // The text of a link without any is its target, so that there is something to click.
        "ac:link" if element.text().trim().is_empty() => true,
        // The levels of a list that begin without an item are white space at the start of the text.
        "ac:link" if has(element, &|child| matches!(child.name.as_str(), "ul" | "ol")) => true,
        // This goes to the page, which Markdown has no form for.
        "ac:link" if element.attribute("ac:anchor").trim().is_empty() && !element.elements().any(is_resource) => true,
        // Without a body it is no item, and a text behind it has no place.
        "ac:task" if !element.elements().any(|child| child.name == "ac:task-body") => true,
        // The text of a link without any is its target. In a heading that makes the heading another one.
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if has(element, &shows_target) => true,
        // The parser drops a note that only the note itself refers to.
        "li" if refers_to_itself(element) => true,
        // No part of a host in a mail address can be longer.
        "a" if element.attribute("href").split(['@', '.']).any(|part| part.len() > 63) => true,
        // The parser takes this for a footnote.
        "ac:image" | "img" => {
            ["ac:alt", "alt"].iter().any(|name| element.attribute(name).trim_start().starts_with('^'))
        }
        // With the mark of the image this is the start of a callout.
        "blockquote"
            if element.text().trim_start().starts_with('[') && has(element, &|child| child.name == "ac:image") =>
        {
            true
        }
        // Formats and blocks in a title move to the body, and only from there to where they stay.
        "ac:parameter" => element.elements().next().is_some(),
        _ => false,
    };
    // A control character becomes a space in a target or a title.
    let is_control = |c: char| c.is_control() && !c.is_ascii_whitespace();
    let has_control = element.attributes.iter().any(|(_, value)| value.contains(is_control));
    let has_entity = element.attributes.iter().any(|(_, value)| has_unknown_entity(value));
    is_known_here || has_control || has_entity || element.children.iter().any(is_known)
}

/// Whether the parser knows an entity in the text that quick-xml does not. Those stand for two characters.
fn has_unknown_entity(text: &str) -> bool {
    text.split('&').skip(1).filter_map(|rest| rest.split_once(';')).any(|(name, _)| {
        !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric())
            && resolve_html5_entity(name).is_none()
            && markdown_to_storage(&format!("&{name};"), &|_| None, &|_| None, &Macros::new(), &THEME)
                .is_ok_and(|body| !body.text.contains('&'))
    })
}

fn is_resource(element: &Element) -> bool {
    element.name.starts_with("ri:")
}

fn shows_target(link: &Element) -> bool {
    link.name == "ac:link" && link.text() == link.attribute("ac:anchor")
}

fn refers_to_itself(note: &Element) -> bool {
    let has_anchor = |start: &str, number: &str| {
        has(note, &|child| child.attribute("ac:name") == "anchor" && child.text().trim() == format!("{start}{number}"))
    };
    note.text().split("fn-").skip(1).any(|rest| {
        let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
        !number.is_empty() && has_anchor("fn-", &number) && has_anchor("fnref-", &number)
    })
}

fn has(element: &Element, is: &dyn Fn(&Element) -> bool) -> bool {
    element.elements().any(|child| is(child) || has(child, is))
}

fn is_block(element: &Element) -> bool {
    !matches!(
        element.name.as_str(),
        "strong"
            | "b"
            | "em"
            | "i"
            | "del"
            | "s"
            | "strike"
            | "u"
            | "ins"
            | "sub"
            | "sup"
            | "small"
            | "code"
            | "samp"
            | "kbd"
            | "tt"
            | "a"
            | "span"
            | "br"
    )
}

/// Whether something in the markup of Jira is known to change when it is read and written again. `nodes` is what its
/// Markdown is as a page, and `first` the markup of that.
pub fn changes_in_wiki(nodes: &[Node], first: &str) -> bool {
    // Each line break in a heading adds a space to the text that a link to it needs.
    let is_heading = |line: &str| line.trim_start().starts_with('h') && line.contains("{anchor:");
    let has_break = first.lines().any(|line| is_heading(line) && line.contains("\\\\"));
    has_break || changes(nodes) || nodes.iter().any(is_loud)
}

/// Whether something in the Markdown is known to be another thing in the markup of Jira. `nodes` is what it is as a page.
pub fn changes_in_markdown(markdown: &str, nodes: &[Node]) -> bool {
    // Behind the anchor of a note or a heading this makes the tag of the anchor a text.
    let is_brace = |line: &str| line.trim_start().starts_with('}');
    let has_brace = markdown.contains("[^") && markdown.split("]:").skip(1).any(is_brace);
    // The writer looks for the end of a macro in code, but not for one with a line break in it.
    let ends = |text: &str| ["{code}", "{noformat}", "{quote}", "{panel}"].map(|end| text.matches(end).count());
    let has_split_end = ends(&markdown.replace(['\n', '\r'], "")) != ends(markdown);
    has_brace || has_split_end || changes(nodes) || nodes.iter().any(|node| is_loud(node) || is_odd(node))
}

/// Whether this has a link or an image without a host, an anchor without a name or a table without text, which are no
/// such things in the markup of Jira.
fn is_odd(node: &Node) -> bool {
    let Node::Element(element) = node else { return false };
    let is_here = match element.name.as_str() {
        "a" => element.attribute("href").ends_with("://"),
        "ri:url" => !element.attribute("ri:value").contains("://"),
        "ac:structured-macro" => element.attribute("ac:name") == "anchor" && element.text().trim().is_empty(),
        "table" => element.text().trim().is_empty(),
        _ => false,
    };
    is_here || element.children.iter().any(is_odd)
}

/// Whether this has an image whose name has no type, or only that. Between its marks that is text for the reader, like
/// `!a!`.
fn is_loud(node: &Node) -> bool {
    const TYPES: &[&str] = &["apng", "avif", "bmp", "gif", "ico", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp"];
    let Node::Element(element) = node else { return false };
    let has_type = |name: &str| {
        name.is_empty()
            || name.len() > 4
                && name.rsplit_once('.').is_some_and(|(_, kind)| TYPES.contains(&&*kind.to_ascii_lowercase()))
    };
    let is_here =
        element.name == "ac:image" && !element.elements().all(|child| has_type(child.attribute("ri:filename")));
    is_here || element.children.iter().any(is_loud)
}
