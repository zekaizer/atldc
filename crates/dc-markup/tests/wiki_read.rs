//! The wiki markup of Jira to Markdown.

mod common;

use std::time::Duration;

use dc_markup::{Converted, markdown_to_wiki, wiki_to_markdown};
use serde::Deserialize;

use common::time;

#[derive(Deserialize)]
struct Case {
    name: String,
    wiki: String,
    markdown: String,
    lost: String,
}

fn convert(wiki: &str) -> Converted {
    wiki_to_markdown(wiki, &["f.txt", "a b.pdf", "d.txt", "../e.svg"], &|_| None)
}

#[test]
fn images_that_have_a_file() {
    let wiki = "!구조 도 (1).svg|width=300,alt=a! !b.svg! [^구조 도 (1).svg] !https://x.y/구조 도 (1).svg!";
    let markdown =
        wiki_to_markdown(wiki, &["구조 도 (1).svg"], &|name| name.starts_with('구').then(|| format!("img/{name}")))
            .text;
    let expected =
        "![a|300](<img/구조 도 (1).svg>) ![](attachment:b.svg) [구조 도 (1).svg](<attachment:구조 도 (1).svg>)";
    assert!(markdown.starts_with(expected), "{markdown}");
}

/// Also shows that no text of a server names a file of the computer.
fn to_wiki(markdown: &str) -> String {
    markdown_to_wiki(markdown, &|path| panic!("attaches {path}: {markdown}"), &|_| None)
        .unwrap_or_else(|problem| panic!("{problem}: {markdown}"))
        .text
}

#[test]
fn every_form_has_its_markdown() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("wiki_read.json")).expect("cases");
    let mut wrong = String::new();
    for Case { name, wiki, markdown, lost } in &cases {
        let got = convert(wiki);
        if (&got.text, &got.lost.to_string()) != (markdown, lost) {
            wrong += &format!(
                "\n{name}\n  want {markdown}\n       lost: {lost}\n  got  {}\n       lost: {}\n",
                got.text, got.lost
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn what_markdown_wrote_comes_back() {
    #[derive(Deserialize)]
    struct Written {
        name: String,
        wiki: String,
    }
    let cases: Vec<Written> = serde_json::from_str(include_str!("wiki.json")).expect("cases");
    let mut wrong = String::new();
    for Written { name, wiki } in &cases {
        // A break at the end of a cell does not show.
        let want = if name == "table-break" { wiki.replace("c \\\\ |", "c |") } else { wiki.clone() };
        let markdown = convert(wiki).text;
        let again = to_wiki(&markdown);
        if again != want {
            wrong += &format!("\n{name}\n  from {wiki}\n  over {markdown}\n  to   {again}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn no_text_names_a_local_file() {
    for wiki in [
        "!../a.svg!",
        "!a.svg!",
        "!a.svg|alt=b\"> ![c](d.svg)!",
        "!a.svg|alt=b\n\n![c](d.svg)!",
        "!a.svg\n\n![c](d.svg)!",
        "!https://a.b/c.svg|title=d) ![e](f.svg)!",
        "![c](d.svg)",
        "[a|../b.svg]",
        "[!a.svg!|../b.svg]",
        "[a|b\n\n![c](d.svg)]",
        "[a|https://b.c\r![c](d.svg)]",
        "[a|https://b.c> ![c](d.svg)]",
        "[^a.pdf\n\n![c](d.svg)]",
        "{a:b=![c](d.svg)}\nc\n{a}",
        "{a:b=c\n\n![c](d.svg)}\nc\n{a}",
        "{panel:title=![c](d.svg)}\na\n{panel}",
        "{code:title=![c](d.svg)}\na\n{code}",
        "{code:java`\n![c](d.svg)}\na\n{code}",
        "{noformat}\n```\n![c](d.svg)\n{noformat}",
        "{{a` ![c](d.svg)}}",
        "{anchor:a\n![c](d.svg)}",
        "a&#10;&#10;[c]: ../d.svg&#10;&#10;![c]",
        "a&NewLine;&#13;[c]: d.svg&#133;&#8232;![c]",
        "{panel:title=a\n\n[c]: d.svg\n\n![c]}\nb\n{panel}",
        "{code:title=a\n\n[c]: d.svg\n\n![c]}\nb\n{code}",
        "{a:b=c\n\n[c]: d.svg\n\n![c]}\nb\n{a}",
        "!a.png|alt=b&#10;&#10;[c]: d.svg&#10;&#10;![c]!",
        "!a&#10;&#10;[c]: d.svg&#10;&#10;![c].png!",
        "[a|https://b.c|d&#10;&#10;[c]: d.svg&#10;&#10;![c]]",
        "[~a&#10;&#10;[c]: d.svg&#10;&#10;![c]]",
        "[^a&#10;&#10;[c]: d.svg&#10;&#10;![c]]",
        "{{a&#10;&#10;[c]: d.svg&#10;&#10;![c]}}",
        "h1. a&#10;&#10;[c]: d.svg&#10;&#10;![c]",
        "|a&#10;&#10;[c]: d.svg&#10;&#10;![c]|",
        "<img src=\"d.svg\">",
        "&#33;[c](d.svg)",
        "\\!\\[c\\]\\(d.svg\\)",
        "{color}\u{feff}[c]: ../d.svg{color}\n\n![c]",
        "&#65279;[c]: ../d.svg\n\n![c]",
        "a{^}[1|#fn1]{^} [b[^1]|https://b.c]<img src=\"d.svg\">\n\n----\n# {anchor:fn1}c",
        "![`[http://[`](d.svg)]",
        "x <foo a=\"> <img src='d.svg'>\">",
        "<foo a=\">\">\n<img src=\"d.svg\">",
        "[{{a\\]:b}}|https://x.y|![](d.svg)]",
        "[^see \\[1\\]: b|https://x.y|![](d.svg)]",
        "[^a\\]:|https://x.y|![](d.svg)]",
    ] {
        to_wiki(&convert(wiki).text);
    }
}

#[test]
fn no_control_character_comes_out() {
    for (wiki, markdown, lost) in [
        ("a&#10;# b&#13;&#10;c", "a # b  c", ""),
        ("a&#27;[2Jb&#155;c&#0;", "a [2Jb c\\&#0;", ""),
        ("a\u{1b}[2Jb\u{9b}c", "a[2Jbc", "control character (2)"),
        ("{panel:title=a\n# b}\nc\n{panel}", "> [!panel] a # b\n> c", ""),
        // Another attachment can have the name with a space.
        ("[^a&#10;b.pdf]", "[^a\\&#10;b.pdf]", ""),
        ("!a&#10;b.png!", "!a b.png!", ""),
    ] {
        let read = convert(wiki);
        assert_eq!((read.text.as_str(), read.lost.to_string().as_str()), (markdown, lost), "{wiki:?}");
    }
}

/// A small text cannot fill the memory of the caller.
#[test]
fn the_markdown_is_not_much_longer() {
    let many = 3_000;
    for wiki in [
        format!("{}|\n{}", "|a".repeat(many), "|a|\n".repeat(many)),
        format!("h1. {}\n{}", "-".repeat(12_000) + "a", "[b|#a]\n".repeat(many)),
        format!("{{anchor:{}a}}b\n{}", "-".repeat(12_000), "[b|#a]\n".repeat(many)),
    ] {
        let markdown = convert(&wiki).text;
        assert!(markdown.len() < 10 * wiki.len(), "{} become {}: {}", wiki.len(), markdown.len(), &wiki[..40]);
    }
}

const PIECES: &str = "{quote} {code} {code:java} {color:red} {color} {anchor:x} {noformat} {panel:title=t} {panel} {foo} \
    {foo:a=b} { } {{ }} {*} {_} {-} * ** _ - + ^ ~ ~~ ?? ` `` [ ] [w|https://a.b] [w|#x] [^f.txt] [~u] | || ! !a.png! \
    !a.png|width=3! !https://a.b/c.png! !a.svg! ![w](a.svg) ]](a.svg) ![c] &#10; &#27; \\ \\\\ &#42; &amp; & ; : $ (x) :) --- ---- https://a.b https://a.b/c_d file: \
    www.a.b a@b.c < > <b> </b> <T> <!-- = [^1] ]( ) ( 가 a 1 ① . , ' \" / % # @";

const SPACED: &[&str] = &[
    " ",
    " ",
    " ",
    " ",
    " ",
    "  ",
    "\t",
    "\u{a0}",
    " -- ",
    " \\\\ ",
    "\n",
    "\n",
    "\n",
    "\n\n",
    "\n\n",
    "\n* ",
    "\n** ",
    "\n# ",
    "\n*# ",
    "\n- ",
    "\n|",
    "\n||",
    "\nh1. ",
    "\nbq. ",
    "\n----\n",
    "\n=",
    "\n-",
    "\n1. ",
    "\n2. ",
    "\n+ ",
    "\n> ",
    "\n#",
    "\n~~~",
    "\n```",
    "[ ] ",
    "☐ ",
    "[a]: ",
    "\n[c]: d.svg\n",
    "&#10;&#10;[c]: d.svg&#10;&#10;",
    "{panel:title=a\n\n[c]: d.svg\n\n![c]}",
    "{code:title=a\n# b}",
];

/// Whatever the text, it is there in the Markdown, which gives markup that reads as the same again.
fn no_text_is_lost_or_becomes_markup(part: u64) {
    // A fixed sequence, so that each run has the same texts.
    let mut state = part;
    let mut next = |count: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % count
    };
    let pieces: Vec<&str> = PIECES.split(' ').collect();
    let mut wrong = String::new();
    for _ in 0..3_000 {
        let mut words = Vec::new();
        let piece = |i: usize| match next(6) {
            0 | 1 => {
                words.push(format!("w{i}w"));
                format!("w{i}w")
            }
            2 | 3 => SPACED[next(SPACED.len())].to_owned(),
            _ => pieces[next(pieces.len())].to_owned(),
        };
        let wiki: String = (0..10).map(piece).collect();
        let read = convert(&wiki);
        let is_same = convert(&wiki).text == read.text;
        let has_control = read.text.contains(|c: char| c.is_control() && !"\n\t".contains(c));
        let mut rest = read.text.as_str();
        let mut has_word = |word: &String| rest.split_once(word.as_str()).map(|(_, after)| rest = after).is_some();
        let has_words = words.iter().all(&mut has_word) || read.lost.to_string().contains("image option");
        let again = to_wiki(&read.text);
        // An anchor that no link goes to can stand between a sign and what the sign is for.
        let stays = wiki.contains("{anchor") || to_wiki(&convert(&again).text) == again;
        if !is_same || has_control || !has_words || !stays {
            wrong += &format!("\n  from {wiki:?}\n  over {:?}\n  to   {again:?}\n  lost {}\n", read.text, read.lost);
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

macro_rules! parts {
    ($($name:ident $part:literal)*) => {
        $(#[test]
        fn $name() {
            no_text_is_lost_or_becomes_markup($part);
        })*
    };
}

parts! {
    no_text_is_lost_or_becomes_markup_0 0
    no_text_is_lost_or_becomes_markup_1 1
    no_text_is_lost_or_becomes_markup_2 2
    no_text_is_lost_or_becomes_markup_3 3
    no_text_is_lost_or_becomes_markup_4 4
    no_text_is_lost_or_becomes_markup_5 5
    no_text_is_lost_or_becomes_markup_6 6
    no_text_is_lost_or_becomes_markup_7 7
}

#[test]
fn a_long_text_takes_no_longer_than_its_length() {
    let pieces = [
        "a",
        "a\n",
        "a \\\\ ",
        "*",
        "* ",
        "*a ",
        "a* ",
        "*a* ",
        "_a",
        "*_a_* ",
        "{*}",
        "{*}a",
        "~",
        "~~a",
        "- ",
        " -- ",
        "`",
        "{",
        "{a",
        "{a}",
        "{a}\n",
        "{quote}",
        "{quote}a",
        "{code}",
        "{code}a{code}",
        "{panel}{color:red}",
        "{color:red}a{color}",
        "{{a}} ",
        "{{*a",
        "[",
        "]",
        "[a",
        "](",
        "[a]",
        "[a|b",
        "[a|http://a.b]",
        "[a|http://a.b",
        "[^a]",
        "[a]: http://a.b\n",
        "!",
        "!a",
        "!a.png!",
        "!a.png|",
        "!http://a",
        "\\",
        "\\\\",
        "&",
        "&amp;",
        "&a",
        "<",
        "<a",
        "<a:",
        "<!--",
        "http://",
        "http://a.b ",
        "www.",
        "@",
        "a@b.",
        "|",
        "|a",
        "|a\n",
        "||a|b|\n",
        "|a|\nb\n",
        "h1. a\n",
        "h1. a\n[b|#a]\n",
        "{anchor:a}[b|#a]",
        "bq. a\n",
        "* a\n",
        "*** a\n* b\n",
        "# a\n#* b\n",
        "* ☐ a\n",
        "(x)",
        ":)",
        "가 ",
        "\u{a0}",
    ];
    std::thread::scope(|scope| {
        // The text after a piece can count for each of the pieces.
        let with_end = [("<", "{{a@b.c>}}"), ("!a.png|", "{anchor:x}!"), ("\n{a", "}")];
        for (piece, end) in pieces.map(|piece| (piece, "")).into_iter().chain(with_end) {
            scope.spawn(move || {
                let text = piece.repeat(100_000 / piece.len()) + end;
                let time = time(|| drop(convert(&text)));
                assert!(time < Duration::from_secs(10), "{piece:?} takes {time:?}");
            });
        }
    });
}

#[test]
fn deep_nesting_is_read() {
    let both = |start: &str, end: &str| format!("{}a{}", start.repeat(10_000), end.repeat(10_000));
    for wiki in [
        both("{quote}", "{quote}"),
        both("{panel:title=b}\n", "{panel}\n"),
        both("{quote}{panel}{color:red}", "{color}{panel}{quote}"),
        both("[", "]"),
        both("{{", "}}"),
        both("*_", "_*"),
        format!("{} a", "*".repeat(10_000)),
        format!("{} a", "#*".repeat(10_000)),
        (0..200).map(|level| format!("{} a\n", "*".repeat(level + 1))).collect(),
    ] {
        let markdown = convert(&wiki).text;
        assert!(to_wiki(&markdown).contains('a'), "{}", &wiki[..40]);
    }
}

/// A name in other capitals does not end a macro, so a quote can be in a quote. With too many levels around it, the sign
/// of a list is text.
#[test]
fn deep_macros_in_lists_are_read() {
    let capitals = |bits: u32| {
        let letter = |(i, c): (usize, char)| if bits >> i & 1 == 1 { c.to_ascii_uppercase() } else { c };
        format!("{{{}}}", "quote".chars().enumerate().map(letter).collect::<String>())
    };
    let starts: String = (0..32).map(|bits| format!("** b {}\n", capitals(bits))).collect();
    let ends: String = (0..32).rev().map(capitals).collect();
    let wiki = to_wiki(&convert(&format!("{starts}a{ends}")).text);
    assert!(wiki.contains('a') && !wiki.contains('-'), "{wiki}");
}
