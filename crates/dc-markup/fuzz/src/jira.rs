//! What has to be true of every result of the converters of wiki markup.
//!
//! No server is here to show the markup, so what the Markdown means is what the body of a page has for it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use dc_markup::{Body, CodeBlock, Files, Macros, markdown_to_storage, markdown_to_wiki, wiki_to_markdown, with_source};

use crate::check::{DRAWING, body_has, diagrams_stay, file, is_named, once, saved, strict, text};
use crate::shown::{Place, letters};
use crate::tree::Node;
use crate::{THEME, known};

/// What the issue has.
const ATTACHMENTS: &[&str] = &["a.png", "b.svg", "c d.pdf"];

/// The Markdown, and what is lost.
fn read(wiki: &str, attachments: &[&str]) -> (String, String) {
    let got = wiki_to_markdown(wiki, attachments, &|_| None, &THEME);
    (got.text, got.lost.to_string())
}

/// The markup that the Markdown of an issue gives. No issue may name a file of the one who reads it, and nothing that the
/// reader makes is nested too deep.
fn write(markdown: &str) -> Body {
    markdown_to_wiki(markdown, &|path| panic!("an issue asks for the file {path:?}\n{markdown}"), &|_| None, &THEME)
        .unwrap_or_else(|problem| panic!("{problem}\n{markdown}"))
}

/// Wiki markup to Markdown.
pub fn is_read(wiki: &str) {
    let (markdown, lost) = read(wiki, ATTACHMENTS);
    let context = || format!("lost: {lost}\n{wiki}\n---\n{markdown}");
    // Each short line can be in many boxes and lists.
    let most = 100 * wiki.len() + 100;
    assert!(markdown.len() <= most, "{} bytes become {}\n{}", wiki.len(), markdown.len(), context());
    let has_control = markdown.contains(|c: char| c.is_control() && !"\n\t".contains(c));
    assert!(!has_control, "a control character, {markdown:?}\n{}", context());

    let ask = |path: &str| panic!("an issue asks for the file {path:?}\n{}", context());
    let Body { text: body, lost: more, .. } = markdown_to_storage(&markdown, &ask, &|_| None, &Macros::new(), &THEME)
        .unwrap_or_else(|problem| panic!("{problem}\n{}", context()));
    let more = more.to_string();
    // The writer of pages names what is no address and no attachment, and an image that is not of the web.
    let is_local = |lost: &str| ["relative link", "image ", "data image"].iter().any(|name| lost.starts_with(name));
    let is_local = more.split(", ").any(is_local);
    assert!(!is_local, "names a local file, {more}\n{}", context());
    let nodes = strict(&body).unwrap_or_else(|e| panic!("not well-formed, {e}\n{}", context()));
    body_has(&nodes, &markdown, &body);
    let mut linked = HashSet::new();
    nodes.iter().for_each(|node| add_linked(node, &mut linked));
    for name in linked {
        assert!(ATTACHMENTS.contains(&name.as_str()), "a link to {name}, which the issue has not\n{}", context());
    }
    for (place, c) in once(wiki) {
        assert!(markdown.contains(c) || is_gone(wiki, place, &lost), "{c} is gone, {}", context());
    }
}

/// Adds the names of the attachments that links go to. An image shows also one that the issue does not have.
fn add_linked(node: &Node, names: &mut HashSet<String>) {
    let Node::Element(element) = node else { return };
    if element.name == "ac:link" {
        names.extend(element.elements().map(|child| child.attribute("ri:filename").to_owned()));
        names.remove("");
    }
    element.children.iter().for_each(|node| add_linked(node, names));
}

/// Whether `lost` names something that can have the letter at `place`.
fn is_gone(wiki: &str, place: usize, lost: &str) -> bool {
    let (before, after) = wiki.split_at(place);
    // The reader sees no control characters.
    let [before, after] = &[before, after].map(|text| text.replace(|c: char| c.is_control() && c != '\n', ""));
    let is_tag = before.contains('{') && after.contains('}');
    let is_image = before.contains('!') && after.contains('!');
    let is_link = before.contains('[') && after.contains(']');
    // Of two such options in one image or tag the last counts, also without a value.
    let is_replaced =
        |option: &str| (is_image || is_tag) && before.contains(&format!("{option}=")) && after.contains(option);
    let names: &[(&str, bool)] = &[
        ("colour", is_tag),
        ("anchor", is_tag),
        ("panel option", is_tag),
        ("code block option", is_tag),
        ("image option", is_image),
        ("thumbnail", is_image),
        ("user link", is_link),
        ("link title", is_link),
        ("link to a missing heading", is_link),
        ("link to a long heading", is_link),
    ];
    // The server shows the name of the user in place of the text.
    let is_user = is_link && after.contains("|~");
    // A language with one of these signs has no form in Markdown.
    let is_language = is_tag && before.to_ascii_lowercase().contains("{code:") && wiki.contains(['`', '\\', '&']);
    names.iter().any(|(name, fits)| *fits && lost.contains(name))
        || is_replaced("alt")
        || is_replaced("title")
        || is_language
        || is_user
}

/// The second time that markup is written and read again gives the Markdown that the first one did.
pub fn settles(wiki: &str) {
    let (markdown, _) = read(wiki, ATTACHMENTS);
    let first = write(&markdown).text;
    // An image that is no picture for the server becomes a link, also to a file that the issue does not have.
    let nodes = body_of(&markdown);
    let names = files_of(&nodes);
    let (again, lost) = read(&first, &names.iter().map(String::as_str).collect::<Vec<_>>());
    let second = write(&again).text;
    let (last, _) = read(&second, &names.iter().map(String::as_str).collect::<Vec<_>>());
    // A list in a macro in a list comes to more levels than the reader takes.
    if again == last || lost.contains("list level") || known::changes_in_wiki(&nodes, &first) {
        return;
    }
    // The first time can make a text of what was a name.
    if known::changes_in_wiki(&body_of(&again), &second) {
        return;
    }
    panic!("not the same\n{wiki}\n---\n{markdown}\n---\n{first}\n---\n{again}\n---\n{second}\n---\n{last}");
}

/// `diagrams_stay` for an issue.
pub fn diagrams_of_an_issue_stay(markdown: &str) {
    let read = |body: &Body, files: Files<'_>| {
        let names: Vec<_> = body.images.iter().map(|image| image.name.as_str()).collect();
        Some(wiki_to_markdown(&body.text, &names, files, &THEME).text)
    };
    diagrams_stay(markdown, &|markdown, draw| markdown_to_wiki(markdown, &file, draw, &THEME).ok(), &read);
}

/// The path of each file in the Markdown is among those that the reader names, and there is no other.
pub fn files_stay(wiki: &str) {
    let asked = RefCell::new(HashSet::new());
    let drawn = with_source(DRAWING, &CodeBlock { info: "a".to_owned(), text: "b\n".to_owned() }).expect("SVG");
    let got = wiki_to_markdown(wiki, ATTACHMENTS, &|name| saved(name, &drawn), &THEME);
    let given: HashSet<_> = got.files.iter().map(|name| format!("img/{name}")).collect();
    let markdown = got.text;
    let ask = |path: &str| {
        asked.borrow_mut().insert(path.to_owned());
        file(path)
    };
    let body =
        markdown_to_wiki(&markdown, &ask, &|_| None, &THEME).unwrap_or_else(|e| panic!("{e}\n{wiki}\n---\n{markdown}"));
    let asked = asked.into_inner();
    // The parser drops a note that only the note itself refers to, with the images in it.
    let is_right = given == asked || asked.is_subset(&given) && body.lost.to_string().contains("unused footnote");
    assert!(is_right, "asks for {asked:?}, not {given:?}\n{wiki}\n---\n{markdown}");
}

/// Markdown to wiki markup.
pub fn is_written(markdown: &str) {
    let Body { text: wiki, lost, images, .. } = match markdown_to_wiki(markdown, &file, &|_| None, &THEME) {
        Ok(body) => body,
        Err(problem) => {
            assert!(problem.contains("nested deeper"), "{problem}\n{markdown}");
            return;
        }
    };
    let lost = lost.to_string();
    let context = || format!("lost: {lost}\n{markdown}\n---\n{wiki}");
    let has_control = wiki.contains(|c: char| c.is_ascii_control() && !"\n\t\u{7f}".contains(c));
    assert!(!has_control, "a control character, {wiki:?}\n{}", context());
    let mut own = HashSet::new();
    for image in &images {
        assert!(own.insert(image.name.clone()), "two images {}\n{}", image.name, context());
        assert!(wiki.contains(&format!("!{}", image.name)), "does not show {}\n{}", image.name, context());
    }
    for (place, c) in once(markdown) {
        let entity = format!("&#{};", u32::from(c));
        let is_shown = wiki.contains(c) || wiki.contains(&entity) || images.iter().any(|image| text(image).contains(c));
        assert!(is_shown || lost.contains(c) || is_named(markdown, place, &lost), "{c} is gone, {}", context());
    }

    // What is lost can change what is around it.
    if !lost.is_empty() {
        return;
    }
    let before = body_of(markdown);
    if known::changes_in_markdown(markdown, &before) {
        return;
    }
    let names = files_of(&before);
    let (again, more) = read(&wiki, &names.iter().map(String::as_str).collect::<Vec<_>>());
    let context = || format!("lost: {more}\n{markdown}\n---\n{wiki}\n---\n{again}");
    // The writer keeps the control characters after U+007E.
    if more.contains("list level") || more.contains("control character") {
        return;
    }
    // The anchor of a link that is only in the text of an image has none.
    assert!(more.is_empty() || more == "anchor", "something is lost in what was written, {}", context());
    let after: HashMap<char, Place> = letters(&body_of(&again)).into_iter().collect();
    for (c, place) in letters(&before) {
        let Some(now) = after.get(&c) else { panic!("{c} is gone when it is read, {}", context()) };
        assert!(place.formats == now.formats, "{c} has {:?}, not {:?}, {}", now.formats, place.formats, context());
        assert!(place.blocks == now.blocks, "{c} is in {:?}, not {:?}, {}", now.blocks, place.blocks, context());
    }
}

/// What the Markdown is as the body of a page.
fn body_of(markdown: &str) -> Vec<Node> {
    let body = markdown_to_storage(markdown, &file, &|_| None, &Macros::new(), &THEME)
        .unwrap_or_else(|e| panic!("{e}\n{markdown}"))
        .text;
    strict(&body).unwrap_or_else(|e| panic!("not well-formed, {e}\n{markdown}\n{body}"))
}

/// The names of the attachments that a body has.
fn files_of(nodes: &[Node]) -> HashSet<String> {
    fn add(node: &Node, names: &mut HashSet<String>) {
        let Node::Element(element) = node else { return };
        names.insert(element.attribute("ri:filename").to_owned());
        element.children.iter().for_each(|node| add(node, names));
    }
    let mut names = HashSet::new();
    nodes.iter().for_each(|node| add(node, &mut names));
    names
}
