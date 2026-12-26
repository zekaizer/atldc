//! Markdown to the wiki markup of Jira.
//!
//! Jira 9.12.42 shows the markup of `wiki.json` as the Markdown means it.

use std::time::{Duration, Instant};

use dc_markup::markdown_to_wiki;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    markdown: String,
    wiki: String,
    lost: String,
}

#[test]
fn every_form_has_its_wiki_markup() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("wiki.json")).expect("cases");
    let mut wrong = String::new();
    for case in &cases {
        let got = markdown_to_wiki(&case.markdown).expect("wiki markup");
        if (&got.text, got.lost.to_string()) != (&case.wiki, case.lost.clone()) {
            let Case { name, wiki, lost, .. } = case;
            wrong += &format!(
                "\n{name}\n  want {wiki}\n       lost: {lost}\n  got  {}\n       lost: {}\n",
                got.text, got.lost
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Fails at the start of a macro, except for a code block.
fn no_macro(wiki: &str) {
    let mut rest = wiki;
    while let Some(c) = rest.chars().next() {
        if let Some(body) = rest.strip_prefix("{code:none}\n") {
            rest = body.split_once("{code}").expect("end of the code").1;
            continue;
        }
        if c == '\\' || rest.starts_with("{{") {
            rest = &rest[c.len_utf8()..];
            rest = rest.get(rest.chars().next().map_or(0, char::len_utf8)..).unwrap_or_default();
            continue;
        }
        assert!(c != '{' || !rest[1..].starts_with(char::is_alphabetic), "{rest}\nin {wiki}");
        rest = &rest[c.len_utf8()..];
    }
}

#[test]
fn awkward_pieces_make_no_macro() {
    const PIECES: &[&str] = &[
        "{quote}",
        "{code:java}",
        "{color:red}",
        "{anchor:x}",
        "{",
        "}",
        "{{",
        "}}",
        "{*}",
        "*",
        "**",
        "_",
        "~~",
        "`",
        "``",
        "[",
        "]",
        "](https://a.b)",
        "](<https://a.b/{x}|y>)",
        "![",
        "|",
        "!",
        "\\",
        "\\\\",
        "\\{",
        "&#123;",
        "&",
        ";",
        "$",
        "(x)",
        ":)",
        "---",
        "- ",
        "# ",
        "1. ",
        "h1. ",
        "bq. ",
        "https://a.b",
        "file:",
        " ",
        "  \n",
        "\n",
        "\n\n",
        "\n| ",
        " |\n|---|\n",
        "가",
        "a",
        "1",
        "①",
        "🫠",
        "\u{200d}",
        "\u{a0}",
        "\t",
    ];
    // A fixed sequence, so that each run has the same texts.
    let mut seed = 1_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        PIECES[(seed >> 16) as usize % PIECES.len()]
    };
    for first in PIECES {
        for second in PIECES {
            for length in 0..8 {
                let mut markdown = format!("{first}{second}");
                (0..length).for_each(|_| markdown += next());
                let wiki = markdown_to_wiki(&markdown).expect("wiki markup").text;
                assert_eq!(wiki, markdown_to_wiki(&markdown).expect("wiki markup").text);
                no_macro(&wiki);
            }
        }
    }
}

#[test]
fn a_long_line_takes_no_longer_than_its_length() {
    let time = |markdown: &str| {
        let start = Instant::now();
        markdown_to_wiki(markdown).expect("wiki markup");
        start.elapsed()
    };
    for piece in [
        "a",
        "*",
        "* ",
        "*a ",
        " *a",
        "a* ",
        "_a_ ",
        "**a**b",
        "~~a~~-",
        "`a`",
        "\\",
        "\\\\",
        "{",
        "{}",
        "[",
        "] ",
        "![",
        "!a ",
        "|",
        "&a",
        "&",
        "a:",
        "(",
        "- ",
        "-",
        "?",
        "http:",
        "[a](https://a.b)",
        "<https://a.b> ",
        "[a](https://a.b \"b\"),",
        "a  \n",
        "가",
    ] {
        let taken = time(&piece.repeat(200_000 / piece.len()));
        assert!(taken < Duration::from_secs(10), "{piece:?} took {taken:?}");
    }
}
