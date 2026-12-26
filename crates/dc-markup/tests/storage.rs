//! Markdown to the storage format of Confluence.
//!
//! Confluence 9.2.31 kept the bodies of `storage.json` as they are, or wrote them itself.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dc_markup::{Body, markdown_to_storage, storage_to_markdown};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Deserialize;
use url::Url;

#[derive(Deserialize)]
struct Case {
    name: String,
    markdown: String,
    storage: String,
    lost: String,
    /// By path.
    #[serde(default)]
    files: HashMap<String, String>,
    /// The name and the content of each.
    #[serde(default)]
    images: Vec<(String, String)>,
}

#[test]
fn every_form_has_its_storage_format() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("storage.json")).expect("cases");
    let mut wrong = String::new();
    for case in &cases {
        let got = markdown_to_storage(&case.markdown, &|path| case.files.get(path).cloned()).expect("storage format");
        let Case { name, storage, lost, images, .. } = case;
        let got_images: Vec<_> = got.images.into_iter().map(|image| (image.name, image.content)).collect();
        if (&got.text, &got.lost.to_string(), &got_images) != (storage, lost, images) {
            wrong += &format!(
                "\n{name}\n  want {storage}\n       lost: {lost}\n       {images:?}\n  got  {}\n       lost: {}\n       {got_images:?}\n",
                got.text, got.lost
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The Markdown of a body, and the body that this Markdown gives.
fn again(storage: &str) -> (String, String) {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let markdown = storage_to_markdown(storage, &base, "DEV", &|_| None).expect("Markdown").text;
    let body = markdown_to_storage(&markdown, &|_| None).expect("storage format").text;
    (markdown, body)
}

/// The cases of `storage.json` with a part that has no Markdown to give it back, and what it becomes.
const CHANGED: &[(&str, &str, &str)] = &[
    // The parts of a list have paragraphs in all of its items or in none.
    ("html-in-a-tight-list", "<li>a<p>b</p></li><li>c</li>", "<li><p>a</p><p>b</p></li><li><p>c</p></li>"),
    // Bold in bold looks the same.
    ("html-around-markdown", "<strong>b</strong>", "b"),
    // A break at the end of a paragraph does not show.
    ("break-tag-at-the-end-of-a-line", "d<br />", "d"),
];

/// The cases that keep all but white space, where a server shows none or one space.
const SPACES: &[&str] = &[
    "callout-unknown-as-written",
    "html-attributes",
    "html-comment",
    "html-details-in-a-line",
    "html-dropped-content",
    "html-heading",
    "image-other-schemes",
    "image-width-in-other-places",
    "svg-that-is-text",
];

/// The cases with text that becomes Markdown.
const NOT_ESCAPED: &[&str] = &[
    "entities",
    "escapes",
    "html-details-around-a-list",
    "html-image-entities",
    "html-image-that-is-text",
    "html-structure",
    "html-unknown-block",
    "svg-broken",
    "svg-marks-in-the-text",
    "svg-that-hides-the-start-of-the-next",
];

#[test]
fn a_body_that_is_read_and_written_again_stays_the_same() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("storage.json")).expect("cases");
    let mut wrong = String::new();
    for Case { name, storage, .. } in &cases {
        let (markdown, mut got) = again(storage);
        let mut want = storage.clone();
        for (_, from, to) in CHANGED.iter().filter(|(changed, ..)| changed == name) {
            want = want.replacen(from, to, 1);
        }
        let is_same = got == want;
        if SPACES.contains(&name.as_str()) {
            (got, want) = (got.split_whitespace().collect(), want.split_whitespace().collect());
        }
        let is_known = NOT_ESCAPED.contains(&name.as_str());
        if (got == want) == is_known || is_same && SPACES.contains(&name.as_str()) {
            wrong += &format!("\n{name}\n  want {want}\n  got  {got}\n  from {markdown:?}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

const BLOCKS: &[&str] = &[
    "<p>가</p>",
    "<h2>나</h2>",
    "<ul><li>다</li><li>라</li></ul>",
    "<ol><li>마</li><li>바</li></ol>",
    "<ul><li><p>사</p><p>아</p></li><li><p>자</p></li></ul>",
    "<ul><li>차<ol><li>카</li></ol></li></ul>",
    "<ol><li><ul><li><hr /></li></ul></li></ol>",
    "<ac:task-list><ac:task><ac:task-id>1</ac:task-id><ac:task-status>complete</ac:task-status><ac:task-body>타</ac:task-body></ac:task></ac:task-list>",
    "<table><thead><tr><th>파</th></tr></thead><tbody><tr><td>하</td></tr></tbody></table>",
    "<table><tbody><tr><td style=\"text-align: right;\">1</td></tr></tbody></table>",
    "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">c</ac:parameter><ac:plain-text-body><![CDATA[a;  \n\n\tb;]]></ac:plain-text-body></ac:structured-macro>",
    "<blockquote><p>거</p></blockquote>",
    "<ac:structured-macro ac:name=\"info\"><ac:parameter ac:name=\"title\">너</ac:parameter><ac:rich-text-body><p>더</p></ac:rich-text-body></ac:structured-macro>",
    "<ac:structured-macro ac:name=\"expand\"><ac:rich-text-body /></ac:structured-macro>",
    "<hr />",
];

/// Two blocks in a row, and each in what can have blocks, stay what they are.
#[test]
fn blocks_that_are_read_and_written_again_stay_the_same() {
    let around = [
        ("", ""),
        ("<blockquote>", "</blockquote>"),
        ("<ac:structured-macro ac:name=\"note\"><ac:rich-text-body>", "</ac:rich-text-body></ac:structured-macro>"),
        ("<ul><li>", "</li><li>a</li></ul>"),
        ("<ol><li><p>a</p>", "</li></ol>"),
        ("<ol><li>a</li><li>", "</li></ol>"),
        (
            "<ac:task-list><ac:task><ac:task-id>1</ac:task-id><ac:task-status>incomplete</ac:task-status><ac:task-body>",
            "</ac:task-body></ac:task></ac:task-list>",
        ),
    ];
    // Each task of a page has a number of its own. If two blocks need a blank line between them, the text of all items is
    // in paragraphs, and else in none.
    let comparable = |storage: &str| {
        let parts =
            storage.split("<ac:task-id>").map(|part| part.split_once("</ac:task-id>").map_or(part, |(_, rest)| rest));
        let storage: String = parts.collect();
        let without = storage.replace("<p>", "").replace("</p>", "");
        if ["<li>a</li>", "incomplete"].iter().any(|item| without.contains(item)) { without } else { storage }
    };
    let mut wrong = String::new();
    for (start, end) in around {
        for a in BLOCKS {
            for b in BLOCKS.iter().chain(&[""]) {
                let storage = [start, *a, *b, end].concat();
                let (markdown, got) = again(&storage);
                if comparable(&got) != comparable(&storage) {
                    wrong += &format!("\n  want {storage}\n  got  {got}\n  from {markdown:?}\n");
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// A relative URL of a page is one on the server. In Markdown it would be a file of the one who writes the page again.
#[test]
fn a_relative_url_does_not_become_a_file() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    for image in
        ["<ac:image><ri:url ri:value=\"../private/plan.svg\" /></ac:image>", "<img src=\"../private/plan.svg\" />"]
    {
        let read = storage_to_markdown(image, &base, "DEV", &|_| None).expect("Markdown");
        assert_eq!(read.text, "![](https://wiki.example.com/private/plan.svg)");
        let written = markdown_to_storage(&read.text, &|_| Some("<svg/>".to_owned())).expect("storage format");
        assert!(written.images.is_empty(), "{}", written.text);
    }
}

const ELEMENTS: &[&str] = &[
    "a",
    "ac:image",
    "ac:link",
    "ac:link-body",
    "ac:parameter",
    "ac:plain-text-body",
    "ac:rich-text-body",
    "ac:structured-macro",
    "ac:task",
    "ac:task-body",
    "ac:task-id",
    "ac:task-list",
    "ac:task-status",
    "blockquote",
    "br",
    "code",
    "del",
    "em",
    "h1",
    "h2",
    "hr",
    "li",
    "ol",
    "p",
    "ri:attachment",
    "ri:url",
    "small",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "u",
    "ul",
];
const MACROS: &[&str] = &["anchor", "code", "expand", "info", "note", "panel", "tip", "warning"];
const PIECES: &[&str] = &[
    "\n",
    "\n\n",
    " ",
    "a",
    "가",
    "<",
    ">",
    "&",
    "&lt;",
    "]]>",
    "<![CDATA[",
    "<ac:structured-macro ac:name=\"html\">",
    "</p>",
    "<b>",
    "*",
    "**",
    "`",
    "```",
    "~~",
    "- ",
    "- [ ] ",
    "1. ",
    "> ",
    "# ",
    "|",
    "\n|-|\n",
    "[a](",
    "https://x.y/",
    ")",
    "\\",
    "\u{1b}",
    "![",
    "attachment:a",
    "[a](#a)",
    "{#a}",
    "[^1]",
    "[^1]: ",
    "[a]: ",
    "[macro a]",
    "> [!info] ",
    "> [!other]- ",
    "<details>",
    "</details>",
    "<summary>",
    "</summary>",
    "<br>",
    "<div>",
    "</div>",
    "</b>",
    "<!--",
    "-->",
    "<script>",
    "</script>",
    "<img src=\"https://x.y/\" width=\"3\" alt=\"",
    "<img src=a>",
    "\">",
    "|3](",
    "<svg>",
    "</svg>",
    "<svg width='3'/>",
    "<title>",
    "![](data:image/svg+xml,%3Csvg/%3E)",
    "![](a.svg)",
];
const SVG_PIECES: &[&str] = &[
    "<svg>", "</svg>", "<svg/>", "<svg a='", "'>", "<g>", "</g>", "\n", "\n\n", "    ", "끝", "`", "> ", "- ", "<!--",
    "-->", "|", "\n|-|\n", "\\", "[", "](", ")", "<div>", "<script>",
];

/// Whatever the text, the body is well-formed, only what the converter knows becomes an element or a macro, a text that
/// is not in the body is not lost in silence, and the images are those of the body.
fn check(markdown: &str) {
    let got = markdown_to_storage(markdown, &|_| Some("<svg/>".to_owned())).expect("storage format");
    let Body { text: body, lost, images } = got;
    let base = Url::parse("https://wiki.example.com").expect("URL");
    assert!(storage_to_markdown(&body, &base, "DEV", &|_| None).is_ok(), "{markdown:?} gives {body}");
    let shown =
        images.iter().map(|image| image.content.matches("끝").count()).sum::<usize>() + body.matches("끝").count();
    assert!(!lost.is_empty() || shown >= markdown.matches("끝").count(), "{markdown:?} gives {body}");
    assert!(!body.contains("svg:"), "{markdown:?} gives {body}");
    for image in &images {
        assert!(body.contains(&format!("ri:filename=\"{}\"", image.name)), "{markdown:?} does not show {}", image.name);
        assert!(is_well_formed(&image.content), "{markdown:?} gives {}", image.content);
    }
    assert_eq!(body.contains(".svg\" />"), !images.is_empty(), "{markdown:?} gives {body}");
    let mut rest = body.as_str();
    while let Some((_, tag)) = rest.split_once('<') {
        if let Some(data) = tag.strip_prefix("![CDATA[") {
            rest = data.split_once("]]>").expect("end of the data").1;
            continue;
        }
        let (tag, after) = tag.split_once('>').expect("end of the tag");
        let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or_default();
        assert!(ELEMENTS.contains(&name), "{markdown:?} gives <{tag}>");
        if let Some(attributes) = tag.strip_prefix("ac:structured-macro ") {
            let name = attributes.strip_prefix("ac:name=\"").and_then(|name| name.strip_suffix('"'));
            assert!(name.is_some_and(|name| MACROS.contains(&name)), "{markdown:?} gives <{tag}>");
        }
        rest = after;
    }
}

fn is_well_formed(xml: &str) -> bool {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if tag.attributes().all(|attribute| attribute.is_ok()) => depth += 1,
            Ok(Event::Empty(tag)) if tag.attributes().all(|attribute| attribute.is_ok()) => {}
            Ok(Event::End(_)) => depth -= 1,
            Ok(Event::Eof) => return depth == 0,
            Ok(Event::Text(_) | Event::Comment(_) | Event::CData(_)) => {}
            _ => return false,
        }
    }
}

/// Checks a `PARTS`th of the texts that `PIECES` make, so that the parts run side by side.
fn no_text_becomes_markup(part: usize) {
    for a in PIECES.iter().skip(part).step_by(PARTS) {
        for b in PIECES {
            check(&["끝\n\n", *a, *b, *a, "끝", *b].concat());
            for c in PIECES {
                check(&[*a, *b, *c, "끝"].concat());
            }
        }
    }
    for a in SVG_PIECES.iter().skip(part).step_by(PARTS) {
        for b in SVG_PIECES {
            for c in SVG_PIECES {
                for d in SVG_PIECES {
                    check(&["<svg>", *a, *b, *c, *d, "</svg>"].concat());
                }
            }
        }
    }
}

const PARTS: usize = 16;

macro_rules! parts {
    ($($name:ident $part:literal)*) => {
        $(#[test]
        fn $name() {
            no_text_becomes_markup($part);
        })*
    };
}

parts! {
    no_text_becomes_markup_0 0
    no_text_becomes_markup_1 1
    no_text_becomes_markup_2 2
    no_text_becomes_markup_3 3
    no_text_becomes_markup_4 4
    no_text_becomes_markup_5 5
    no_text_becomes_markup_6 6
    no_text_becomes_markup_7 7
    no_text_becomes_markup_8 8
    no_text_becomes_markup_9 9
    no_text_becomes_markup_10 10
    no_text_becomes_markup_11 11
    no_text_becomes_markup_12 12
    no_text_becomes_markup_13 13
    no_text_becomes_markup_14 14
    no_text_becomes_markup_15 15
}

/// The time grows with the length of the text, not with its square.
#[test]
fn long_texts_take_no_longer_than_their_length() {
    let svg = "<svg><text>a</text></svg>";
    let in_cells = format!("| a |\n|---|\n| {} | {} |", "<svg>".repeat(20_000), "</svg>".repeat(20_000));
    let quoted: String = (0..5_000).map(|i| format!("{}{svg}\n\n", "> ".repeat(i % 20))).collect();
    let texts = [
        ("<svg>", "<svg>".repeat(50_000)),
        ("nested", "<svg>".repeat(50_000) + &"</svg>".repeat(50_000)),
        ("nested in a block", "<div>\n".to_owned() + &"<svg>\n".repeat(50_000) + &"</svg>\n".repeat(50_000)),
        ("nested around an error", "<svg>".repeat(50_000) + "&" + &"</svg>".repeat(50_000)),
        ("comments", "<svg><!--".repeat(50_000)),
        ("data", "<svg><![CDATA[".repeat(50_000)),
        ("instructions", "<svg><?a ".repeat(50_000)),
        ("attributes", "<svg><a b='".repeat(50_000)),
        ("quotes in blocks", format!("<div>{}", "\n<svg a=\"".repeat(50_000))),
        ("marks", "<svg:0:".repeat(50_000)),
        ("many", svg.repeat(20_000)),
        ("many in blocks", format!("{svg}\n\n").repeat(20_000)),
        ("cells", in_cells),
        ("cells of a row", format!("|{0}\n|{1}\n|{0}", format!("{svg}|").repeat(10_000), "-|".repeat(10_000))),
        ("quotes", quoted),
        ("one file", "![](a.svg)".repeat(20_000)),
        ("attributes of one tag", format!("<svg {}/>", (0..50_000).map(|i| format!("a{i}='' ")).collect::<String>())),
        (
            "namespaces",
            (0..20_000).map(|i| format!("<svg xmlns:a{i}='b'>")).collect::<String>() + &"</svg>".repeat(20_000),
        ),
        ("entities", format!("<svg a='{0}'>{0}</svg>", "&nbsp;".repeat(50_000))),
    ];
    let file = &format!("<svg><!--{}--></svg>", "a".repeat(1_000_000));
    std::thread::scope(|scope| {
        for (name, text) in &texts {
            scope.spawn(move || {
                let start = Instant::now();
                assert!(markdown_to_storage(text, &|_| Some(file.clone())).is_ok(), "{name}");
                assert!(start.elapsed() < Duration::from_secs(10), "{name} takes {:?}", start.elapsed());
            });
        }
    });
}

/// An entity of a file can stand for a long text, and an attribute can have it many times.
#[test]
fn entities_of_a_file_do_not_add_up() {
    let long = "a".repeat(200_000);
    let file =
        format!("<!DOCTYPE svg [<!ENTITY a '{long}'>]><svg a='{0}'><title>{0}</title></svg>", "&a;".repeat(200_000));
    let start = Instant::now();
    let got = markdown_to_storage("![b](a.svg)", &|_| Some(file.clone())).expect("storage format");
    assert_eq!(got.images.len(), 1);
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn deep_nesting_is_an_error() {
    let error = |markdown: String| markdown_to_storage(&markdown, &|_| None).err().unwrap_or_default();
    let too_deep = "the Markdown is nested deeper than 200 levels";
    let around = |open: &str, close: &str, count| open.repeat(count) + "a" + &close.repeat(count);
    assert_eq!(error("> ".repeat(150) + "a"), "");
    assert_eq!(error("> ".repeat(100_000) + "a"), too_deep);
    for (open, close) in [("<b>", "</b>"), ("<details>\n\n", "\n\n</details>"), ("<div><i>", "</i></div>")] {
        assert_eq!(error(around(open, close, 150)), "", "{open}");
        assert_eq!(error(around(open, close, 20_000)), too_deep, "{open}");
        assert_eq!(error(around(open, "", 20_000)), "", "{open}");
    }
    assert_eq!(error("> ".repeat(110) + &around("<b>", "</b>", 110)), too_deep);
    assert_eq!(error(around("<div>", "</div>", 100_000)), "");
}
