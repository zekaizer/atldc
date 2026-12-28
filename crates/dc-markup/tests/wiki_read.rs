//! The wiki markup of Jira to Markdown.

mod common;

use std::time::Duration;

use dc_markup::{
    CodeBlock, Converted, File, Macros, markdown_to_wiki, storage_to_markdown, wiki_to_markdown, with_source,
};
use serde::Deserialize;
use url::Url;

use common::{THEME, UNSTYLED, time};

#[derive(Deserialize)]
struct Case {
    name: String,
    wiki: String,
    markdown: String,
    lost: String,
}

fn convert(wiki: &str) -> Converted {
    wiki_to_markdown(wiki, &["f.txt", "a b.pdf", "d.txt", "../e.svg"], &|_| None, &THEME)
}

#[test]
fn images_that_have_a_file() {
    let wiki = "!구조 도 (1).svg|width=300,alt=a! !b.svg! [^구조 도 (1).svg] !https://x.y/구조 도 (1).svg!";
    let markdown = wiki_to_markdown(
        wiki,
        &["구조 도 (1).svg"],
        &|name| name.starts_with('구').then(|| File { path: format!("img/{name}"), content: b"" }),
        &THEME,
    )
    .text;
    let expected =
        "![a|300](<img/구조 도 (1).svg>) ![](attachment:b.svg) [구조 도 (1).svg](<attachment:구조 도 (1).svg>)";
    assert!(markdown.starts_with(expected), "{markdown}");
}

#[test]
fn a_file_of_draw_io_comes_back_with_its_name() {
    let write = |markdown: &str, width: u32| {
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\"/>");
        let body =
            markdown_to_wiki(markdown, &|_| Some(svg.clone().into_bytes()), &|_| None, &UNSTYLED).expect("wiki markup");
        (body.images[0].name.clone(), body.text)
    };
    let (name, wiki) = write("![a](img/net.drawio.svg)", 40);
    assert!(name.starts_with("net-") && name.ends_with(".drawio.svg"), "{name}");
    assert_eq!(wiki, format!("!{name}|width=40,alt=a!"));

    let read = wiki_to_markdown(&wiki, &[&name], &|name| Some(File { path: name.to_owned(), content: b"" }), &THEME);
    assert_eq!(read.text, format!("![a|40]({name})"));
    assert_eq!(write(&read.text, 40), (name.clone(), wiki));

    let (changed, _) = write(&read.text, 41);
    assert!(changed != name && changed.len() == name.len(), "{name} becomes {changed}");
    assert!(changed.starts_with("net-") && changed.ends_with(".drawio.svg"), "{changed}");
}

#[test]
fn an_image_with_a_code_block_is_one() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\"/>";
    let block = CodeBlock { info: "dot x".to_owned(), text: "a -> b\n".to_owned() };
    let svg = with_source(svg, &block).expect("SVG");
    let file = |name: &str| (name == "a.svg").then(|| File { path: name.to_owned(), content: svg.as_bytes() });
    let block = "```dot x\na -> b\n```";
    for (wiki, markdown, lost, is_file) in [
        ("!a.svg!", block, "", false),
        ("x\n\n !a.svg|width=40! \n\ny", &format!("x\n\n{block}\n\ny"), "", false),
        ("!a.svg|width=30,alt=z!", block, "image size, image text", false),
        ("* !a.svg!", "-\n  ```dot x\n  a -> b\n  ```", "", false),
        ("{quote}\n!a.svg!\n{quote}", "> ```dot x\n> a -> b\n> ```", "", false),
        ("x !a.svg!", "x ![](a.svg)", "", true),
        ("|!a.svg!|", "|  |\n| --- |\n| ![](a.svg) |", "", true),
        ("!b.svg!", "![](attachment:b.svg)", "", false),
    ] {
        let got = wiki_to_markdown(wiki, &["a.svg", "b.svg"], &file, &THEME);
        let files: Vec<_> = got.files.iter().map(String::as_str).collect();
        let expected: &[&str] = if is_file { &["a.svg"] } else { &[] };
        assert_eq!((&*got.text, &*got.lost.to_string(), &files[..]), (markdown, lost, expected), "{wiki}");
    }
}

/// A server can send a short text that shows a large image many times.
#[test]
fn an_image_that_is_shown_often() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let block = CodeBlock { info: "dot".to_owned(), text: "a -> b\n".repeat(20_000) };
    let small = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let large = small.replace("/>", &format!(">{}</svg>", "<path d=\"M10 20h100\"/>".repeat(50_000)));
    let with_source = with_source(small, &block).expect("SVG");
    for (svg, is_code) in [(&with_source, true), (&large, false)] {
        let file = |name: &str| Some(File { path: name.to_owned(), content: svg.as_bytes() });
        let wiki = "!a.svg!\n\n".repeat(1000);
        let storage = "<p><ac:image><ri:attachment ri:filename=\"a.svg\"/></ac:image></p>".repeat(1000);
        let read_wiki = || wiki_to_markdown(&wiki, &["a.svg"], &file, &THEME);
        let read_storage = || {
            storage_to_markdown(&storage, &base, "DEV", &file, &Macros::new(), &|_| None, &UNSTYLED).expect("Markdown")
        };
        for read in [&read_wiki as &dyn Fn() -> Converted, &read_storage] {
            let mut got = None;
            let time = time(|| got = Some(read()));
            assert!(time < Duration::from_secs(5), "takes {time:?}");
            let Some(Converted { text, files, as_code, .. }) = got else { panic!("no text") };
            assert!(text.len() < 1_100_000, "{} bytes", text.len());
            assert_eq!(text.matches("```dot").count(), if is_code { 7 } else { 0 });
            assert_eq!(text.matches("![](a.svg)").count(), if is_code { 993 } else { 1000 });
            assert_eq!((files.len(), as_code.len()), (1, usize::from(is_code)));
        }
    }
}

/// Also shows that no text of a server names a file of the computer.
fn to_wiki(markdown: &str) -> String {
    markdown_to_wiki(markdown, &|path| panic!("attaches {path}: {markdown}"), &|_| None, &UNSTYLED)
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
        "[~a](#b)",
        "[~a](#b",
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
