//! What has to be true of every result. A panic is a wrong one.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use dc_markup::{
    Body, Changed, CodeBlock, Draw, File, Files, Image, Macros, Stored, Users, change_storage, has_image_ending,
    is_image, markdown_to_storage, source, storage_to_markdown, with_source,
};
use url::Url;

use crate::shown::{is_letter, letters, shown};
use crate::tree::{Element, Node, parse};
use crate::{THEME, known};

/// Of the converters.
const DEEPEST: usize = 200;

/// The files that a text can have images of. The path says what is in one.
pub fn file(path: &str) -> Option<Vec<u8>> {
    match path {
        _ if path.contains("none") => None,
        _ if path.contains("broken") => Some(b"<svg>".to_vec()),
        _ if path.ends_with(".svg") => {
            Some(format!("<svg><title>{}</title></svg>", quick_xml::escape::escape(path)).into_bytes())
        }
        _ => Some([b"\x89PNG\r\n\x1a\n", path.as_bytes()].concat()),
    }
}

pub fn text(image: &Image) -> Cow<'_, str> {
    String::from_utf8_lossy(&image.content)
}

fn write(markdown: &str) -> Option<Body> {
    write_with(markdown, &file)
}

/// The body that the Markdown of a page gives. No page may name a file of the one who reads it.
fn write_page(markdown: &str) -> Option<Body> {
    write_with(markdown, &|path| panic!("a page asks for the file {path:?}\n{markdown}"))
}

fn write_with(markdown: &str, file: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Body> {
    match markdown_to_storage(markdown, file, &|_| None, &Macros::new(), &THEME) {
        Ok(body) => Some(body),
        Err(problem) => {
            assert!(problem.contains("nested deeper"), "{problem}\n{markdown}");
            None
        }
    }
}

/// The Markdown of a body, and what is lost.
fn read(storage: &str) -> Result<(String, String), String> {
    read_with(storage, &|_| None)
}

fn read_with(storage: &str, users: Users<'_>) -> Result<(String, String), String> {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    storage_to_markdown(storage, &base, "DEV", &|_| None, &Macros::new(), users, &THEME)
        .map(|got| (got.text, got.lost.to_string()))
}

/// As `read`, for a body that is well-formed and not nested too deep. `None` is one with too large tables.
fn read_page(storage: &str) -> Option<(String, String)> {
    let got = read(storage);
    if let Err(problem) = &got {
        assert!(problem.contains("cells"), "{problem}\n{storage}");
    }
    got.ok()
}

/// The attributes that each element of the writer can have.
const ELEMENTS: &[(&str, &[&str])] = &[
    ("a", &["href"]),
    ("ac:image", &["ac:alt", "ac:title", "ac:width"]),
    ("ac:link", &["ac:anchor"]),
    ("ac:link-body", &[]),
    ("ac:parameter", &["ac:name"]),
    ("ac:plain-text-body", &[]),
    ("ac:rich-text-body", &[]),
    ("ac:structured-macro", &["ac:name"]),
    ("ac:task", &[]),
    ("ac:task-body", &[]),
    ("ac:task-id", &[]),
    ("ac:task-list", &[]),
    ("ac:task-status", &[]),
    ("blockquote", &[]),
    ("br", &[]),
    ("code", &["style"]),
    ("del", &[]),
    ("em", &[]),
    ("h1", &[]),
    ("h2", &[]),
    ("h3", &[]),
    ("h4", &[]),
    ("h5", &[]),
    ("h6", &[]),
    ("hr", &[]),
    ("li", &[]),
    ("ol", &[]),
    ("p", &[]),
    ("ri:attachment", &["ri:filename"]),
    ("ri:url", &["ri:value"]),
    ("ri:user", &["ri:username", "ri:userkey"]),
    ("small", &[]),
    ("span", &["style"]),
    ("strong", &[]),
    ("sub", &[]),
    ("sup", &[]),
    ("table", &[]),
    ("tbody", &[]),
    ("td", &["style"]),
    ("th", &["style"]),
    ("thead", &[]),
    ("tr", &[]),
    ("u", &[]),
    ("ul", &[]),
];
const MACROS: &[&str] = &["anchor", "code", "expand", "info", "note", "panel", "tip", "warning"];
const SCHEMES: &[&str] = &["http", "https", "ftp", "mailto", "file"];

/// Markdown to storage format.
pub fn written(markdown: &str) {
    let Some(Body { text: body, lost, images, .. }) = write(markdown) else { return };
    let lost = lost.to_string();
    let nodes = strict(&body).unwrap_or_else(|e| panic!("not well-formed, {e}\n{markdown}\n{body}"));
    let names = body_has(&nodes, markdown, &body);
    for (_, rest) in
        body.match_indices("<ac:link ac:anchor=\"fn").map(|(place, start)| body.split_at(place + start.len() - 2))
    {
        let name = rest.split('"').next().unwrap_or_default();
        let has_place = body.contains(&format!("<ac:parameter ac:name=\"\">{name}</ac:parameter>"));
        assert!(has_place || !is_note(name), "a link to {name} goes nowhere\n{markdown}\n{body}");
    }

    let mut own = HashSet::new();
    for image in &images {
        assert!(own.insert(image.name.clone()), "two images {}\n{markdown}", image.name);
        assert!(names.contains(&image.name), "the body does not show {}\n{markdown}\n{body}", image.name);
        assert!(is_image(&image.content), "no image {}\n{markdown}", image.name);
        if image.media_type != "image/svg+xml" {
            continue;
        }
        let document = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        let svg = text(image);
        if let Err(e) = roxmltree::Document::parse_with_options(&svg, document) {
            panic!("broken image, {e}\n{markdown}\n{svg}");
        }
    }
    for name in names.difference(&own) {
        assert!(lost.contains(&format!("attachment {name}")), "no image {name}, lost: {lost}\n{markdown}\n{body}");
    }
    let has_mark = |text: &str| text.split("svg:").skip(1).any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    // An escape in it hides that the text has a mark of its own.
    let source = markdown.replace(|c: char| c.is_ascii_control(), "");
    assert!(
        !has_mark(&body) || has_mark(&source) || source.contains(['&', '\\']),
        "a mark is left\n{markdown}\n{body}"
    );

    for (place, c) in once(markdown) {
        let is_shown = body.contains(c) || images.iter().any(|image| text(image).contains(c));
        assert!(is_shown || is_named(markdown, place, &lost), "{c} is gone, lost: {lost}\n{markdown}\n{body}");
    }
}

/// The names of the images in a body, which has only the elements that the writer makes.
pub fn body_has(nodes: &[Node], markdown: &str, body: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    nodes.iter().for_each(|node| known(node, markdown, body, &mut names));
    nodes.iter().for_each(|node| no_link_in_a_link(node, false, markdown, body));
    names
}

/// The letters that a text has once, with their places.
pub fn once(text: &str) -> Vec<(usize, char)> {
    let mut counts: HashMap<char, usize> = HashMap::new();
    let letters = || text.char_indices().filter(|(_, c)| is_letter(*c));
    letters().for_each(|(_, c)| *counts.entry(c).or_default() += 1);
    letters().filter(|(_, c)| counts[c] == 1).collect()
}

/// By a reader that takes nothing but XML. The body then goes through that of the product.
pub fn strict(body: &str) -> Result<Vec<Node>, String> {
    let document = format!("<x xmlns:ac=\"a\" xmlns:ri=\"r\">{body}</x>");
    roxmltree::Document::parse(&document).map_err(|e| e.to_string())?;
    parse(body, usize::MAX - 1).ok_or_else(|| "for the reader of the product".to_owned())
}

fn known(node: &Node, markdown: &str, body: &str, names: &mut HashSet<String>) {
    let Node::Element(element) = node else { return };
    let Element { name, attributes, children } = element;
    let allowed = ELEMENTS.iter().find(|(known, _)| known == name).map(|(_, attributes)| *attributes);
    let is_known = allowed.is_some_and(|allowed| attributes.iter().all(|(name, _)| allowed.contains(&name.as_str())));
    let scheme = |url: &str| url.split(':').next().unwrap_or_default().to_ascii_lowercase();
    let is_fine = is_known
        && match name.as_str() {
            "ac:structured-macro" => MACROS.contains(&element.attribute("ac:name")) || is_notation(element),
            "a" => SCHEMES.contains(&scheme(element.attribute("href")).as_str()),
            "ri:url" => matches!(scheme(element.attribute("ri:value")).as_str(), "http" | "https"),
            "ac:image" => {
                element.attributes.iter().all(|(name, value)| name != "ac:width" || value.parse::<u32>().is_ok())
            }
            _ => true,
        };
    assert!(is_fine, "an element that is not allowed: {name} {attributes:?}\n{markdown}\n{body}");
    // Only a link can go to any file, so a file name in one is no image.
    if name == "ri:attachment" && is_own(element.attribute("ri:filename")) {
        names.insert(element.attribute("ri:filename").to_owned());
    }
    children.iter().for_each(|node| known(node, markdown, body, names));
}

/// Whether the writer makes this from the notation for a macro without a body.
pub fn is_notation(element: &Element) -> bool {
    let is_parameter = |node: &Node| match node {
        Node::Element(child) => {
            child.name == "ac:parameter"
                && !child.attribute("ac:name").is_empty()
                && !child.children.iter().any(|node| matches!(node, Node::Element(_)))
        }
        Node::Text(_) => false,
    };
    !MACROS.contains(&element.attribute("ac:name")) && element.children.iter().all(is_parameter)
}

/// Whether this is the name of an anchor that the writer makes for a footnote.
fn is_note(name: &str) -> bool {
    let number = name.strip_prefix("fnref-").or_else(|| name.strip_prefix("fn-"));
    number.is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

fn no_link_in_a_link(node: &Node, is_inside: bool, markdown: &str, body: &str) {
    let Node::Element(element) = node else { return };
    // A footnote can be there.
    let is_link = element.name == "a" || element.name == "ac:link" && !is_note(element.attribute("ac:anchor"));
    assert!(!is_link || !is_inside, "a link in a link\n{markdown}\n{body}");
    element.children.iter().for_each(|node| no_link_in_a_link(node, is_inside || is_link, markdown, body));
}

/// Whether this is the name of an image as the writer makes it.
fn is_own(name: &str) -> bool {
    let stem = name.rsplit_once('.').filter(|_| has_image_ending(name)).map(|(stem, _)| stem);
    let hash = stem.and_then(|stem| stem.rsplit_once('-')).map(|(_, hash)| hash);
    hash.is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether `lost` names something that can have the letter at `place`, by what is around it.
pub fn is_named(markdown: &str, place: usize, lost: &str) -> bool {
    let (before, after) = markdown.split_at(place);
    let line =
        [before.rsplit(['\n', '\r']).next().unwrap_or_default(), after.split(['\n', '\r']).next().unwrap_or_default()]
            .concat();
    // An SVG in a row can have line breaks.
    let row = before.rsplit("\n\n").next().unwrap_or_default().to_owned() + &line;
    let lower = before.to_ascii_lowercase();
    let has_tag = before.contains('<') && after.contains('>');
    let is_target = ["](", "]:", "<"].iter().any(|start| before.contains(start));
    let names: &[(&str, bool)] = &[
        ("HTML comment", before.contains("<!--")),
        ("<script>", lower.contains("<script")),
        ("<style>", lower.contains("<style")),
        ("<iframe>", lower.contains("<iframe")),
        ("table cell", row.contains('|')),
        ("unused footnote", before.contains("[^")),
        ("unused link definition", before.contains('[') && markdown.contains("]:")),
        ("HTML attribute", has_tag),
        ("<", has_tag),
        ("link title", is_target),
        ("code block option", before.contains("```") || before.contains("~~~")),
        ("callout metadata", line.contains("[!")),
        ("link ", is_target),
        ("relative link", is_target),
        ("image ", is_target),
        ("data image", is_target),
        ("relative image", is_target),
        ("broken SVG", is_target),
        // The start is the name that the writer of wiki markup has for it.
        ("title format", before.contains("[!") || lower.contains("<summary")),
    ];
    // Of two attributes with the same name HTML has the first.
    let tags = ["<img", "<a"].map(|start| lower.rsplit_once(start).map_or("", |(_, tag)| tag));
    let is_repeated = |name: &str| has_tag && tags.iter().any(|tag| tag.matches(name).count() > 1);
    let is_repeated = ["alt", "title", "src", "width", "href"].into_iter().any(is_repeated);
    // An end tag has no attributes.
    let is_end = lower.rsplit_once("</").is_some_and(|(_, tag)| tag.contains([' ', '\t', '\n']) && !tag.contains('>'));
    names.iter().any(|(name, fits)| *fits && lost.contains(name)) || is_repeated || is_end || is_name(before, after)
}

/// Whether this is where a link or a footnote has only a name, which a reader does not see.
fn is_name(before: &str, after: &str) -> bool {
    let is_note = before.rsplit('[').next().is_some_and(|name| name.starts_with('^') && !name.contains(']'));
    let is_label = before.contains('[') && after.contains(']');
    // Of a link in the text of an image only the text is left, and an image has no place in a file.
    let line = before.rsplit("\n\n").next().unwrap_or_default();
    // A target ends at the first `)` that has no `(` in it.
    let is_open = |target: &str| {
        let mut depth = 1;
        target.chars().for_each(|c| depth += if depth > 0 { i32::from(c == '(') - i32::from(c == ')') } else { 0 });
        depth > 0
    };
    let is_target = line.match_indices("](").any(|(start, _)| is_open(&line[start + 2..]));
    let is_part = line.split_once("![").is_some_and(|(_, image)| {
        is_target && image.contains('[') || image.contains("](") && image.contains(['#', '?'])
    });
    // What is between the type and the data has no meaning for an SVG.
    let is_part = is_part || is_target && line.contains("data:image/svg");
    // The target of such a link can be in a definition, also in one in a quote or a list.
    let is_mark = |c: char| c.is_whitespace() || c.is_ascii_digit() || ">-*+.)".contains(c);
    let is_definition = |line: &str| line.trim_start_matches(is_mark).starts_with('[') && line.contains("]:");
    let is_part = is_part || line.lines().any(is_definition) && after.contains("![");
    is_note || is_part || is_label && (before.contains("][") || after.contains("]:"))
}

/// Storage format to Markdown.
pub fn is_read(storage: &str) {
    let Some(nodes) = parse(storage, DEEPEST) else {
        drop(read(storage));
        return;
    };
    let Some((markdown, lost)) = read_page(storage) else { return };
    // Also what is known to change may not name a file, and may have no image that a viewer opens from another place than
    // the web.
    let Some(Body { text: body, lost: more, .. }) = write_page(&markdown) else { return };
    let more = more.to_string();
    let is_elsewhere = |lost: &str| {
        let what = lost.split(" (").next().unwrap_or(lost);
        // One without a name is `attachment:`.
        what.starts_with("image ") && what.ends_with(':') && what != "image attachment:"
    };
    assert!(!more.split(", ").any(is_elsewhere), "has an image that is not of the web, {more}\n{storage}\n{markdown}");
    if known::changes(&nodes) {
        return;
    }
    let after = parse(&body, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{storage}\n{body}"));

    let context = || format!("lost: {lost}\n{storage}\n---\n{markdown}\n---\n{body}");
    let (before, after) = (letters(&nodes), letters(&after));
    let places: HashMap<char, &crate::shown::Place> = after.iter().map(|(c, place)| (*c, place)).collect();
    let in_attributes = |c: char| storage.matches(c).count() > 1;
    for (c, place) in &before {
        assert!(markdown.contains(*c), "{c} is gone, {}", context());
        assert!(body.contains(*c), "{c} is gone when it is written again, {}", context());
        let Some(now) = places.get(c) else { continue };
        if !place.is_plain || in_attributes(*c) {
            continue;
        }
        // An anchor in the text is one of Markdown if a link goes to it.
        if lost.contains("text like an anchor") {
            continue;
        }
        assert!(place.formats == now.formats, "{c} has {:?}, not {:?}, {}", now.formats, place.formats, context());
        assert!(place.blocks == now.blocks, "{c} is in {:?}, not {:?}, {}", now.blocks, place.blocks, context());
    }
}

/// A body of only what the writer makes shows the same after it was read and written again.
pub fn page_stays(storage: &str) {
    let nodes = parse(storage, DEEPEST).unwrap_or_else(|| panic!("the input is not well-formed\n{storage}"));
    let Some((markdown, lost)) = read_page(storage) else { return };
    let Some(Body { text: body, .. }) = write_page(&markdown) else { return };
    if lost.contains("text like an anchor") || known::changes(&nodes) {
        return;
    }
    let after = parse(&body, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{storage}\n{body}"));
    same(storage, &nodes, &markdown, &body, &after);
}

fn same(from: &str, before: &[Node], markdown: &str, to: &str, after: &[Node]) {
    let (want, got) = (shown(before), shown(after));
    if want != got {
        let place = want.iter().zip(&got).take_while(|(a, b)| a == b).count();
        let near =
            |parts: &[crate::shown::Part]| format!("{:?}", &parts[place.min(parts.len())..parts.len().min(place + 4)]);
        panic!("not the same: want {}\ngot {}\n{from}\n---\n{markdown}\n---\n{to}", near(&want), near(&got));
    }
}

/// What the writer made shows the same after it was read and written again.
pub fn written_stays(markdown: &str) {
    let Some(Body { text: body, lost, .. }) = write(markdown) else { return };
    // An anchor in a title is lost, but not the links to it.
    if lost.to_string().contains("title formatting") && body.contains("ac:anchor=") {
        return;
    }
    let nodes = parse(&body, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{markdown}\n{body}"));
    if parse(&body, DEEPEST).is_none() {
        drop(read(&body));
        return;
    }
    let Some((again, lost)) = read_page(&body) else { return };
    let Some(Body { text: second, .. }) = write_page(&again) else { return };
    if lost.contains("text like an anchor") || known::changes(&nodes) {
        return;
    }
    let after = parse(&second, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{again}\n{second}"));
    same(&body, &nodes, &again, &second, &after);
    settles(&second);
}

/// The second time that a body is read and written again shows what the first one did.
pub fn settles(storage: &str) {
    let again = |storage: &str| {
        let nodes = parse(storage, DEEPEST)?;
        let (markdown, _) = read_page(storage)?;
        let body = write_page(&markdown)?.text;
        (!known::changes(&nodes)).then_some((nodes, body))
    };
    let Some((_, first)) = again(storage) else { return };
    let Some((before, second)) = again(&first) else { return };
    let after = parse(&second, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{first}\n{second}"));
    same(&format!("{storage}\n---\n{first}"), &before, "", &second, &after);
}

pub const DRAWING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\"/>";

/// The file of an attached image. Each SVG is drawn from a code block.
pub fn saved<'a>(name: &str, drawn: &'a str) -> Option<File<'a>> {
    let content = if name.ends_with(".svg") { drawn } else { "" };
    has_image_ending(name).then(|| File { path: format!("img/{name}"), content: content.as_bytes() })
}

/// A code block that became an image comes back as it was. `write` and `read` are the converters of one server.
pub fn diagrams_stay(
    markdown: &str,
    write: &dyn Fn(&str, Draw<'_>) -> Option<Body>,
    read: &dyn Fn(&Body, Files<'_>) -> Option<String>,
) {
    let blocks = |body: &Body| -> HashSet<CodeBlock> {
        body.images
            .iter()
            .filter(|image| image.name.ends_with(".svg"))
            .filter_map(|image| source(&image.content))
            .collect()
    };
    // A page has `text` for a block without a language.
    let draw: Draw<'_> = &|block| match block.language() {
        "" | "text" => None,
        _ if block.text.contains("https") => Some(Err("https".to_owned())),
        _ => Some(Ok(DRAWING.to_owned())),
    };
    let Some(body) = write(markdown, draw) else { return };
    let file = |name: &str| {
        let image = body.images.iter().find(|image| image.name == name)?;
        Some(File { path: name.to_owned(), content: &image.content })
    };
    let Some(again) = read(&body, &file) else { return };
    let Some(second) = write(&again, draw) else { return };
    let (before, after) = (blocks(&body), blocks(&second));
    assert!(before == after, "{before:?} are now {after:?}\n{markdown}\n---\n{}\n---\n{again}", body.text);
}

/// `diagrams_stay` for a page.
pub fn diagrams_of_a_page_stay(markdown: &str) {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let read = |body: &Body, files: Files<'_>| {
        Some(storage_to_markdown(&body.text, &base, "DEV", files, &Macros::new(), &|_| None, &THEME).ok()?.text)
    };
    diagrams_stay(
        markdown,
        &|markdown, draw| markdown_to_storage(markdown, &file, draw, &Macros::new(), &THEME).ok(),
        &read,
    );
}

/// Some of the languages and macros that the generators make. A page has `text` for a block without a language, so that is
/// none of them.
fn macros() -> Macros {
    let macros = [("c", "html"), ("a\\b", "noformat"), ("a`b", "a]b"), ("&", "info")];
    macros.into_iter().map(|(language, name)| (language.to_owned(), name.to_owned())).collect()
}

/// A code block that became a macro comes back as it was, and nobody is asked to draw it.
pub fn macros_stay(markdown: &str) {
    let macros = macros();
    let write = |markdown: &str| {
        let draw: Draw<'_> = &|block| {
            assert!(!macros.contains_key(block.language()), "asks to draw {block:?}\n{markdown}");
            None
        };
        let body = markdown_to_storage(markdown, &file, draw, &macros, &THEME).ok()?;
        let nodes = strict(&body.text).unwrap_or_else(|e| panic!("not well-formed, {e}\n{markdown}\n{}", body.text));
        let mut blocks = Vec::new();
        nodes.iter().for_each(|node| add_code(node, &mut blocks));
        blocks.retain(|(name, _)| macros.values().any(|known| known == name));
        let names: BTreeSet<_> = blocks.iter().map(|(name, _)| name.clone()).collect();
        assert!(names == body.macros, "names {:?}\n{markdown}\n{}", body.macros, body.text);
        Some((body.text, blocks))
    };
    let Some((body, before)) = write(markdown) else { return };
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let Ok(again) = storage_to_markdown(&body, &base, "DEV", &|_| None, &macros, &|_| None, &THEME) else { return };
    let Some((_, after)) = write(&again.text) else { return };
    assert!(before == after, "{before:?} are now {after:?}\n{markdown}\n---\n{body}\n---\n{}", again.text);
}

/// Adds the name of each macro with code, and the code without the empty lines around it, which the reader leaves out.
fn add_code(node: &Node, blocks: &mut Vec<(String, String)>) {
    let Node::Element(element) = node else { return };
    let code = element.elements().find(|child| child.name == "ac:plain-text-body").map(Element::text);
    blocks.extend(code.map(|code| (element.attribute("ac:name").to_owned(), code.trim_matches('\n').to_owned())));
    element.children.iter().for_each(|node| add_code(node, blocks));
}

/// A page can be read with macros if it can be read without them.
pub fn is_read_with_macros(storage: &str) {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let got = storage_to_markdown(storage, &base, "DEV", &|_| None, &macros(), &|_| None, &THEME);
    assert!(got.is_ok() == read(storage).is_ok(), "{:?}\n{storage}", got.err());
}

/// The path of each file in the Markdown is among those that the reader names, and there is no other, also not in what is
/// known to change.
pub fn files_stay(storage: &str) {
    let Some(nodes) = parse(storage, DEEPEST) else { return };
    let asked = RefCell::new(HashSet::new());
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let drawn = with_source(DRAWING, &CodeBlock { info: "a".to_owned(), text: "b\n".to_owned() }).expect("SVG");
    let Ok(got) =
        storage_to_markdown(storage, &base, "DEV", &|name| saved(name, &drawn), &Macros::new(), &|_| None, &THEME)
    else {
        return;
    };
    let given: HashSet<_> = got.files.iter().map(|name| format!("img/{name}")).collect();
    let ask = |path: &str| {
        asked.borrow_mut().insert(path.to_owned());
        file(path)
    };
    if markdown_to_storage(&got.text, &ask, &|_| None, &Macros::new(), &THEME).is_err() {
        return;
    }
    let asked = asked.into_inner();
    let is_right = given == asked || asked.is_subset(&given) && known::changes(&nodes);
    assert!(is_right, "asks for {asked:?}, not {given:?}\n{storage}\n---\n{}", got.text);
}

/// The name for the key of the generators, which also make mentions with this name.
fn user(_: &str) -> Option<String> {
    Some("a".to_owned())
}

fn change(storage: &str, markdown: &str) -> Changed {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let old = Stored { storage, base: &base, space: "DEV", attachment: &|_| None, users: &user };
    change_storage(&old, markdown, &|_| None, &|_| None, &Macros::new(), &THEME)
        .unwrap_or_else(|e| panic!("{e}\n{storage}\n---\n{markdown}"))
}

/// A body whose Markdown is the same stays byte for byte.
pub fn unchanged_stays(storage: &str) {
    if parse(storage, DEEPEST).is_none() {
        return;
    }
    let Ok((markdown, lost)) = read_with(storage, &user) else { return };
    // Markdown can have fewer levels, and the name of a user in code is a text that nobody asks for.
    if write(&markdown).is_none() || lost.contains("link in code") && markdown.contains("@a") {
        return;
    }
    let got = change(storage, &markdown);
    let is_same = got.body.text == storage && got.lost.is_empty() && got.body.images.is_empty();
    assert!(is_same, "lost: {}\n{storage}\n---\n{markdown}\n---\n{}", got.lost, got.body.text);
}

/// How often each thing is in a text of `Lost`.
fn counts(text: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for what in text.split(", ").filter(|what| !what.is_empty()) {
        let several = what.strip_suffix(')').and_then(|what| what.rsplit_once(" ("));
        let several = several.and_then(|(what, count)| Some((what, count.parse().ok()?)));
        let (what, count) = several.unwrap_or((what, 1));
        *counts.entry(what).or_default() += count;
    }
    counts
}

/// Adds the names of the macros that have a body.
fn add_with_body<'n>(node: &'n Node, names: &mut HashSet<&'n str>) {
    let Node::Element(element) = node else { return };
    if element.elements().any(|child| child.name.ends_with("-body")) {
        names.insert(element.attribute("ac:name"));
    }
    element.children.iter().for_each(|node| add_with_body(node, names));
}

/// Adds how many macros of each name there are, as `Lost` names them.
fn count_macros(node: &Node, counts: &mut HashMap<String, usize>) {
    let Node::Element(element) = node else { return };
    if element.name == "ac:structured-macro" {
        *counts.entry(format!("macro {}", element.attribute("ac:name"))).or_default() += 1;
    }
    element.children.iter().for_each(|node| count_macros(node, counts));
}

/// In a link the notation is text. A link that the writer does not make can stay around a macro that is new.
fn has_macro_in_a_link(node: &Node, is_inside: bool) -> bool {
    let Node::Element(element) = node else { return false };
    let is_link = matches!(element.name.as_str(), "a" | "ac:link");
    is_inside && element.name == "ac:structured-macro"
        || element.children.iter().any(|node| has_macro_in_a_link(node, is_inside || is_link))
}

/// The notation does not say that a macro had a body, so a change makes no other macro with one of these names.
fn as_text(markdown: &str, names: &HashSet<&str>) -> String {
    const START: &str = "[macro ";
    let (mut text, mut rest) = (String::new(), markdown);
    while let Some(at) = rest.find(START) {
        text += &rest[..at];
        rest = &rest[at..];
        let mut depth = 0;
        let is_end = |c: char| {
            depth += i32::from(c == '[') - i32::from(c == ']');
            depth == 0
        };
        let label = rest.find(is_end).map_or("", |end| &rest[..=end]);
        let is_escaped = text.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1;
        let has_body = rest[START.len()..].split([':', ']']).next().is_some_and(|name| names.contains(name));
        let is_macro =
            || write_with(label, &|_| None).is_some_and(|body| body.text.starts_with("<p><ac:structured-macro"));
        if label.is_empty() || is_escaped || !has_body || !is_macro() {
            text += START;
            rest = &rest[START.len()..];
            continue;
        }
        // Without the macro a mark in it is one, and so is a backslash, but for that of a bar in a cell.
        let is_in_cell = text.rsplit('\n').next().is_some_and(|line| line.contains('|'));
        let mut chars = label.chars().peekable();
        while let Some(c) = chars.next() {
            let is_bar = is_in_cell && c == '\\' && chars.peek() == Some(&'|');
            text.extend((c.is_ascii_punctuation() && !is_bar).then_some('\\').into_iter().chain([c]));
            text.extend(chars.next_if(|_| is_bar));
        }
        rest = &rest[label.len()..];
    }
    text + rest
}

/// A body with a change of its Markdown shows what the Markdown shows, and what is gone of the rest is named.
pub fn change_shows(storage: &str, edit: impl Fn(&str) -> String) {
    let Some(nodes) = parse(storage, DEEPEST) else { return };
    let Ok((markdown, lost)) = read_with(storage, &user) else { return };
    let new = edit(&markdown);
    let none = |_: &str| None;
    // The kept anchor of a footnote that is none any more is that of a new one with this number.
    if new.contains("{#fn")
        || lost.contains("text like an anchor")
        || known::changes(&nodes)
        || nodes.iter().any(|node| has_macro_in_a_link(node, false))
        || write_with(&new, &none).is_none()
    {
        return;
    }
    let Changed { body: Body { text: got, lost: simplified, .. }, lost: refused, removed, .. } = change(storage, &new);
    let context = || format!("{storage}\n---\n{markdown}\n---\n{new}\n---\n{got}");
    let after = parse(&got, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{}", context()));
    if let Ok((_, left)) = read_with(&got, &user) {
        let named = [refused, removed, simplified].map(|lost| lost.to_string()).join(", ");
        let [before, left, named] = [&lost, &left, &named].map(|lost| counts(lost));
        let [macros, macros_left] = [&nodes, &after].map(|nodes| {
            let mut counts = HashMap::new();
            nodes.iter().for_each(|node| count_macros(node, &mut counts));
            counts
        });
        for (what, count) in before {
            let mut gone = count.saturating_sub(left.get(what).copied().unwrap_or_default());
            // Without a parameter that the notation cannot have, a macro is still there, but no loss.
            if let Some(count) = macros.get(what) {
                gone = gone.min(count.saturating_sub(macros_left.get(what).copied().unwrap_or_default()));
            }
            // The Markdown shows an anchor.
            let is_named = what == "anchor" || named.get(what).copied().unwrap_or_default() >= gone;
            assert!(is_named, "{gone} {what} without a word: {named:?}\n{}", context());
        }
    }
    // Both are read and written once more, as that makes one of the many forms of a body.
    let mut with_body = HashSet::new();
    nodes.iter().for_each(|node| add_with_body(node, &mut with_body));
    let settled = |body: &str| {
        let (markdown, _) = read_with(body, &user).ok()?;
        let markdown = as_text(&markdown, &with_body);
        Some((write_with(&markdown, &none)?.text, markdown))
    };
    let Some(Body { text: whole, .. }) = write_with(&as_text(&new, &with_body), &none) else { return };
    let (Some((want, _)), Some((is, again))) = (settled(&whole), settled(&got)) else { return };
    if known::changes(&after) || parse(&whole, DEEPEST).is_none_or(|nodes| known::changes(&nodes)) {
        return;
    }
    let parsed = |body: &str| parse(body, usize::MAX - 1).unwrap_or_else(|| panic!("not well-formed\n{body}"));
    same(&context(), &parsed(&want), &again, &is, &parsed(&is));
}
