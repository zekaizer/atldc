//! Markdown to the wiki markup of Jira.
//!
//! Jira 9.12.42 shows the markup of `wiki.json` as the Markdown means it.

mod common;

use std::time::Duration;

use dc_markup::{Macros, markdown_to_storage, markdown_to_wiki, own_images, wiki_to_markdown};
use serde::Deserialize;

use common::{THEME, UNSTYLED, time};

#[derive(Deserialize)]
struct Case {
    name: String,
    markdown: String,
    wiki: String,
    lost: String,
}

/// The caller asks the server for these users before it sends the text.
#[test]
fn the_mentioned_users_are_named() {
    let markdown = "[~kim] [~lee] **[~kim]** `[~park]` \\[~choi] [~userkey:2c92]\n\n[~jung]: a b";
    let names = ["jung", "kim", "lee", "userkey:2c92"];
    let wiki = markdown_to_wiki(markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup");
    let storage =
        markdown_to_storage(markdown, &|_| None, &|_| None, &Macros::new(), &UNSTYLED).expect("storage format");
    let read = wiki_to_markdown(&wiki.text, &[], &|_| None, &UNSTYLED);
    assert_eq!((read.text.as_str(), read.lost.to_string().as_str()), (markdown, ""));
    for users in [wiki.users, storage.users, read.users] {
        assert_eq!(users.into_iter().collect::<Vec<_>>(), names);
    }
}

#[test]
fn every_form_has_its_wiki_markup() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("wiki.json")).expect("cases");
    let mut wrong = String::new();
    for case in &cases {
        let got = markdown_to_wiki(&case.markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup");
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

/// The colour is around each code that is in no link, changes nothing else, and is not lost when the text is read.
#[test]
fn inline_code_has_the_colour_of_the_theme() {
    let start = "{color:#006c7a}";
    for (markdown, wiki) in [
        ("`a`", "@{{a}}{color}"),
        ("가`a`나", "가@{{a}}{color}나"),
        ("`a``b` ", "@{{a``b}}{color}"),
        ("**`a`**를", "{*}@{{a}}{color}{*}를"),
        ("~~b `a`~~", "-b @{{a}}{color}-"),
        // `${color}` and `{{color}` are something else.
        ("$`a` {`a`} }`a`{", "&#36;@{{a}}{color} \\{@{{a}}{color}&#125; }@{{a}}{color}\\{"),
        ("## b `a`", "h2. b @{{a}}{color}"),
        ("| `a` |\n|---|\n| `b` |", "|| @{{a}}{color} ||\n| @{{b}}{color} |"),
        // A link has a colour of its own.
        ("[`a`](https://x.y) `b`", "[{{a}}|https://x.y] @{{b}}{color}"),
        // The server takes the coloured text out first, so the space in it does not end the address before it.
        ("[a](https://x.y)`b c`[d](https://x.y)", "[a|https://x.y|]@{{b c}}{color}[d|https://x.y]"),
        ("> [!note] `a`\n> `b`", "{panel:title=a|bgColor=#deebff}\n@{{b}}{color}\n{panel}"),
    ] {
        let got = markdown_to_wiki(markdown, &|_| None, &|_| None, &THEME).expect("wiki markup").text;
        assert_eq!(got, wiki.replace('@', start), "{markdown}");
    }

    let cases: Vec<Case> = serde_json::from_str(include_str!("wiki.json")).expect("cases");
    let bare = |wiki: &str| {
        let wiki = wiki.replace(start, "").replace("{color}", "").replace("&#36;", "$").replace("&#125;", "}");
        wiki.replace("{{{}", "{{").replace("{}}}", "}}")
    };
    let mut coloured = 0;
    for Case { name, markdown, .. } in &cases {
        let write = |theme| markdown_to_wiki(markdown, &|_| None, &|_| None, theme).expect("wiki markup");
        let read = |wiki: &str| {
            let got = wiki_to_markdown(wiki, &[], &|_| None, &THEME);
            (got.text, got.lost.to_string())
        };
        let (plain, themed) = (write(&UNSTYLED), write(&THEME));
        coloured += themed.text.matches(start).count();
        assert_eq!(bare(&themed.text), bare(&plain.text), "{name}");
        assert_eq!(themed.lost.to_string(), plain.lost.to_string(), "{name}");
        assert_eq!(read(&themed.text), read(&plain.text), "{name}: {}", themed.text);
    }
    assert!(coloured > 10, "only {coloured} codes have a colour");
}

#[test]
fn a_checkbox_that_is_not_lost_comes_back() {
    let mixed = "list with checkboxes and other items";
    for (markdown, back, lost) in [
        ("- [ ] a\n- [x] b", "- [ ] a\n- [x] b", ""),
        ("- a\n\n* [ ] b", "- a\n\n* [ ] b", ""),
        ("- a\n- [ ] b\n- [x] c\n- d", "- a\n\n* [ ] b\n* [x] c\n\n- d", mixed),
        ("- a\n  - [ ] b\n- [x] **c**\n  - d", "- a\n  - [ ] b\n\n* [x] **c**\n  - d", mixed),
        ("> - [ ] a\n> - b", "> - [ ] a\n>\n> * b", mixed),
    ] {
        let wiki = markdown_to_wiki(markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup");
        assert_eq!(wiki.lost.to_string(), lost, "{markdown}");
        assert_eq!(wiki_to_markdown(&wiki.text, &[], &|_| None, &UNSTYLED).text, back, "{}", wiki.text);
    }
    // A sign without a text is no checkbox, so its list has none.
    let wiki =
        markdown_to_wiki("- [ ] a\n- [x]\n  ```\n  b\n  ```", &|_| None, &|_| None, &UNSTYLED).expect("wiki markup");
    assert_eq!(wiki.lost.to_string(), "checkbox (2)", "{}", wiki.text);
}

#[test]
fn the_names_of_images_are_found_in_the_text_that_shows_them() {
    let file = |path: &str| {
        Some(match path.rsplit_once('.').expect("ending").1 {
            "svg" => format!("<svg><title>{path}</title></svg>").into_bytes(),
            "png" => [b"\x89PNG\r\n\x1a\n", path.as_bytes()].concat(),
            "jpeg" => b"\xff\xd8\xff\xe0".to_vec(),
            "gif" => b"GIF89a".to_vec(),
            "webp" => b"RIFF\0\0\0\0WEBP".to_vec(),
            _ => b"BM\0\0\0\0\0\0\0\0".to_vec(),
        })
    };
    let markdown = "a_![](그림_1-b.svg)_ ![](x.drawio.svg) ![](x.drawio.png) ![](e.jpeg) ![](f.gif) ![](g.webp) ![](h.bmp)\n\n\
                    | ![](c.png) | [![](d.svg)](https://a.b) |\n|-|-|";
    let wiki = markdown_to_wiki(markdown, &file, &|_| None, &UNSTYLED).expect("wiki markup");
    let storage = markdown_to_storage(markdown, &file, &|_| None, &Macros::new(), &UNSTYLED).expect("storage format");
    for body in [wiki, storage] {
        let names: Vec<_> = body.images.iter().map(|image| image.name.clone()).collect();
        assert_eq!(names.len(), 9, "{names:?}");
        assert_eq!(own_images(&body.text), names.into_iter().collect(), "{}", body.text);
    }
    for other in [
        "a.svg",
        "a-0123456789abcde.svg",
        "a-0123456789ABCDEF.svg",
        "-0123456789abcdef.svg",
        "a-0123456789abcdef.svgz",
        "a-0123456789abcdef.txt",
        "a-0123456789abcdef.jpeg",
        "a-0123456789abcdef.drawio.gif",
        "a-0123456789abcdef",
        "a0123456789abcdef.svg",
        "a-0123456789abcde가.svg",
    ] {
        assert_eq!(own_images(&format!("!{other}!")).len(), 0, "{other}");
    }
}

#[test]
fn an_svg_is_an_image_to_attach() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="120"><title>구조</title></svg>"#;
    let body = markdown_to_wiki(
        &format!("앞 {svg}\n\n| ![\\|50](①.svg) |\n|---|"),
        &|path| (path == "①.svg").then(|| svg.replace("구조", "표").into_bytes()),
        &|_| None,
        &UNSTYLED,
    );
    let body = body.expect("wiki markup");
    let names: Vec<_> = body.images.iter().map(|image| image.name.as_str()).collect();
    let [first, second] = names[..] else { panic!("{names:?}") };
    assert!(first.starts_with("image-") && second.starts_with("--"), "{names:?}");
    assert_eq!(body.text, format!("앞 !{first}|width=120,alt=구조!\n\n|| !{second}|width=50! ||"));
    assert_eq!(body.images[0].content, svg.as_bytes());
    assert!(body.lost.is_empty(), "{}", body.lost);
}

#[test]
fn an_svg_that_the_text_does_not_show_is_not_attached() {
    let markdown = "> [!info] a <svg xmlns=\"http://www.w3.org/2000/svg\"><title>b</title></svg>\n> c";
    let body = markdown_to_wiki(markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup");
    assert_eq!((body.images.len(), body.lost.to_string().as_str()), (0, "title format"), "{}", body.text);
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
                let wiki = markdown_to_wiki(&markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup").text;
                assert_eq!(
                    wiki,
                    markdown_to_wiki(&markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup").text
                );
                no_macro(&wiki);
            }
        }
    }
}

#[test]
fn a_long_line_takes_no_longer_than_its_length() {
    let time = |markdown: &str| {
        time(|| drop(markdown_to_wiki(markdown, &|_| None, &|_| None, &UNSTYLED).expect("wiki markup")))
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
        "[~a](b) ",
        "[~a](",
        "[~a](<",
        "[~a](#b \"",
        "[~a](#b \\\" (",
        "[macro a: b=1](",
        "[macro a: b=[",
        "a  \n",
        "가",
    ] {
        let taken = time(&piece.repeat(200_000 / piece.len()));
        assert!(taken < Duration::from_secs(10), "{piece:?} took {taken:?}");
    }
}
