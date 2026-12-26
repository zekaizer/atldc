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
    "ac:parameter",
    "ac:plain-text-body",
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
    "strong",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "ul",
];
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
];

/// Whatever the text, the body is well-formed, and only what the converter knows becomes an element or a macro.
#[test]
fn no_text_becomes_markup() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let check = |markdown: String| {
        let body = markdown_to_storage(&markdown).expect("storage format").text;
        assert!(storage_to_markdown(&body, &base, "DEV").is_ok(), "{markdown:?} gives {body}");
        let mut rest = body.as_str();
        while let Some((_, tag)) = rest.split_once('<') {
            if let Some(data) = tag.strip_prefix("![CDATA[") {
                rest = data.split_once("]]>").expect("end of the data").1;
                continue;
            }
            let (tag, after) = tag.split_once('>').expect("end of the tag");
            let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or_default();
            assert!(ELEMENTS.contains(&name), "{markdown:?} gives <{tag}>");
            assert!(
                name != "ac:structured-macro"
                    || matches!(tag, "/ac:structured-macro" | "ac:structured-macro ac:name=\"code\"")
            );
            rest = after;
        }
    };
    for a in PIECES {
        for b in PIECES {
            for c in PIECES {
                check([*a, *b, *c, "x"].concat());
                check(["x\n\n", *a, *b, *a, *c, "x", *b].concat());
            }
        }
    }
}

#[test]
fn deep_nesting_is_an_error() {
    let error = |markdown: String| markdown_to_storage(&markdown).err().unwrap_or_default();
    assert_eq!(error("> ".repeat(150) + "a"), "");
    assert_eq!(error("> ".repeat(100_000) + "a"), "the Markdown is nested deeper than 200 levels");
}
