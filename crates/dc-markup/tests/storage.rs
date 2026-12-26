//! Markdown to the storage format of Confluence.
//!
//! Confluence 9.2.31 kept the bodies of `storage.json` as they are, or wrote them itself.

use dc_markup::{markdown_to_storage, storage_to_markdown};
use serde::Deserialize;
use url::Url;

#[derive(Deserialize)]
struct Case {
    name: String,
    markdown: String,
    storage: String,
    lost: String,
}

#[test]
fn every_form_has_its_storage_format() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("storage.json")).expect("cases");
    let mut wrong = String::new();
    for case in &cases {
        let got = markdown_to_storage(&case.markdown).expect("storage format");
        if (&got.text, got.lost.to_string()) != (&case.storage, case.lost.clone()) {
            let Case { name, storage, lost, .. } = case;
            wrong += &format!(
                "\n{name}\n  want {storage}\n       lost: {lost}\n  got  {}\n       lost: {}\n",
                got.text, got.lost
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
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
];

/// Whatever the text, the body is well-formed, only what the converter knows becomes an element or a macro, and a
/// text that is not in the body is not lost in silence.
///
/// This checks a `PARTS`th of the texts, so that the parts run side by side.
fn no_text_becomes_markup(part: usize) {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let check = |markdown: String| {
        let got = markdown_to_storage(&markdown).expect("storage format");
        let body = got.text;
        assert!(storage_to_markdown(&body, &base, "DEV").is_ok(), "{markdown:?} gives {body}");
        assert!(
            !got.lost.is_empty() || body.matches("끝").count() >= markdown.matches("끝").count(),
            "{markdown:?} gives {body}"
        );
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
    };
    for a in PIECES.iter().skip(part).step_by(PARTS) {
        for b in PIECES {
            check(["끝\n\n", *a, *b, *a, "끝", *b].concat());
            for c in PIECES {
                check([*a, *b, *c, "끝"].concat());
            }
        }
    }
}

const PARTS: usize = 8;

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
}

#[test]
fn deep_nesting_is_an_error() {
    let error = |markdown: String| markdown_to_storage(&markdown).err().unwrap_or_default();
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
