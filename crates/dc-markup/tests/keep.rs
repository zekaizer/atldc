//! A change of the Markdown of a body changes only the parts of the body that it is about.

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use dc_markup::{
    Changed, CodeBlock, File, Macros, NewMacro, Stored, change_storage, markdown_to_storage, storage_to_markdown,
    with_source,
};
use url::Url;

use common::{THEME, UNSTYLED, time};

const TOC: &str = r#"<ac:structured-macro ac:name="toc" ac:macro-id="1"><ac:parameter ac:name="maxLevel">2</ac:parameter></ac:structured-macro>"#;
const STATUS: &str = r#"<ac:structured-macro ac:name="status"><ac:parameter ac:name="colour">Green</ac:parameter><ac:parameter ac:name="title">DONE</ac:parameter></ac:structured-macro>"#;
/// With a text of its own it is no mention.
const USER: &str = r#"<ac:link><ri:user ri:userkey="k1" /><ac:link-body>@k1</ac:link-body></ac:link>"#;

fn base() -> Url {
    Url::parse("https://wiki.example").expect("a URL")
}

fn read(storage: &str) -> String {
    storage_to_markdown(storage, &base(), "DOC", &|_| None, &Macros::new(), &|_| None, &UNSTYLED)
        .expect("Markdown")
        .text
}

fn change(storage: &str, markdown: &str) -> Changed {
    let base = base();
    let old = Stored { storage, base: &base, space: "DOC", attachment: &|_| None, users: &|_| None };
    change_storage(&old, markdown, &|_| None, &|_| None, &Macros::new(), &UNSTYLED).expect("a body")
}

/// A macro without what the server adds.
fn new(stored: &str) -> String {
    stored.replace(" ac:macro-id=\"1\"", "")
}

/// Puts `to` in the place of `from` in the Markdown of `storage`, which must become `want` and lose `lost`.
#[track_caller]
fn check(storage: &str, [from, to]: [&str; 2], want: &str, lost: &str) {
    let markdown = read(storage);
    assert!(markdown.contains(from), "{from:?} is not in {markdown:?}");
    let new = markdown.replacen(from, to, 1);
    let got = change(storage, &new);
    assert_eq!(got.body.text, want, "of {new:?}");
    assert_eq!(got.lost.to_string(), lost);
    assert_eq!(read(want), new);
}

/// As `check`, with the change of the storage format in the place of the whole.
#[track_caller]
fn check_piece(storage: &str, markdown: [&str; 2], [from, to]: [&str; 2], lost: &str) {
    assert_eq!(storage.matches(from).count(), 1, "{from:?}");
    check(storage, markdown, &storage.replace(from, to), lost);
}

#[test]
fn the_same_text_leaves_the_body_as_it_is() {
    let storage = format!(
        "\n<ac:layout><ac:layout-section ac:type=\"single\"><ac:layout-cell><h1 class=\"x\">A &amp; b&nbsp;</h1>{TOC}<p style=\"text-align: center;\">to <b>c</b> {USER} <br/></p><p></p>\
         <table><tbody><tr><th>1</th><td colspan=\"2\"/></tr></tbody></table></ac:layout-cell></ac:layout-section></ac:layout>\n"
    );
    let markdown = read(&storage);
    let forms = [
        markdown.clone(),
        format!("{markdown}\n"),
        markdown.replace('\n', "\r\n") + "\r\n",
        markdown.replace("\n\n", "\n\n\n"),
        // Another way to write the same.
        markdown.replace("**c**", "__c__"),
    ];
    for new in forms {
        let got = change(&storage, &new);
        assert_eq!(got.body.text, storage, "of {new:?}");
        assert!(got.lost.is_empty() && got.body.lost.is_empty() && got.body.images.is_empty());
    }
}

#[test]
fn one_word_changes_in_its_place() {
    let red = "<p class=\"x\"><span style=\"color: red;\">one two</span> three</p>";
    check_piece(red, ["two", "2 & 3"], ["two", "2 &amp; 3"], "");
    check_piece(red, ["one ", ""], ["one ", ""], "");
    check_piece(red, [" three", ""], [" three", ""], "");
    check_piece(red, ["two", "two and"], ["two", "two and"], "");
    check_piece(
        red,
        ["three", "**3** [x](https://a.example/)"],
        ["three", "<strong>3</strong> <a href=\"https://a.example/\">x</a>"],
        "",
    );
    check_piece("<h2>A&nbsp;b &amp; c</h2>", ["b & c", "b or c"], ["&amp;", "or"], "");
    check_piece("<p>a <a class=\"x\" href=\"https://a.example/\">b c</a> d</p>", ["b c", "b, c"], ["b c", "b, c"], "");
    check_piece(
        "<p><ac:inline-comment-marker ac:ref=\"1\">Not</ac:inline-comment-marker> yet</p>",
        ["Not yet", "Not now"],
        ["yet", "now"],
        "",
    );
    // The element would be left without text.
    check(red, ["one two three", "three"], "<p class=\"x\">three</p>", "colour");
    // White space on both sides of an end counts as one.
    check("<p><u>a </u> b, c</p>", ["a</u> b", "a</u>"], "<p><u>a</u>, c</p>", "");
}

#[test]
fn a_link_to_an_app_does_not_become_a_mention() {
    let link = r#"<a href="slack://user?id=1">~kim</a>"#;
    check(&format!("<p>{link} b</p>"), [" b", " c"], &format!("<p>{link} c</p>"), "");
}

#[test]
fn the_colour_of_normal_text_can_go() {
    let text = |colour: &str| format!("<p><span style=\"color: {colour};\">one two</span> three</p>");
    let normal = text("var(--ds-text,#333333)");
    check_piece(&normal, ["two", "2"], ["two", "2"], "");
    check(&normal, ["one two three", "three"], "<p>three</p>", "");
    check(&text("var(--ds-text-subtle,#44546f)"), ["one two three", "three"], "<p>three</p>", "colour");
}

#[test]
fn elements_that_show_text_by_themselves_stay_whole() {
    let user = "<ac:link><ri:user ri:userkey=\"k1\" /></ac:link>";
    let line = format!("<p>By {user} on <time datetime=\"2026-12-28\" /> {STATUS}</p>");
    check_piece(&line, ["By", "From"], ["By", "From"], "");
    check_piece(&line, ["on", "and me on"], ["on", "and me on"], "");
    check_piece(&line, ["DONE]", "DONE], late"], ["</p>", ", late</p>"], "");
    check_piece(&line, ["2026-12-28", "2027-01-15"], ["2026-12-28", "2027-01-15"], "");
    check_piece(&line, ["DONE", "OPEN"], ["DONE", "OPEN"], "");
    check(&line, ["2026-12-28", "soon"], &format!("<p>By {user} on soon {STATUS}</p>"), "date");
}

#[test]
fn blocks_change_one_by_one() {
    let storage = format!(
        "<ac:layout><ac:layout-section><ac:layout-cell><p>a <u style=\"color: red;\"><br/></u></p></ac:layout-cell><ac:layout-cell>{TOC}<p>{USER}</p></ac:layout-cell></ac:layout-section></ac:layout>"
    );
    let toc = "[macro toc: maxLevel=2]";
    // A new block goes behind the one before it, into the same cell.
    check_piece(&storage, [toc, &format!("## B\n\n{toc}")], ["</u></p>", "</u></p><h2>B</h2>"], "");
    check_piece(&storage, [toc, &format!("{toc}\n\nb")], [TOC, &format!("{TOC}<p>b</p>")], "");
    check_piece("<p>a</p>", ["a", "b\n\na"], ["<p>a", "<p>b</p><p>a"], "");
    // One that is taken out is no loss.
    check(&format!("<p>a</p>{TOC}<p>b</p>"), [&format!("{toc}\n\n"), ""], "<p>a</p><p>b</p>", "");
    // If one of several is gone and another one changed, it is open which.
    let two = format!("<p>a {USER}</p><p>b</p>");
    check(&two, ["a @k1\n\nb", "c"], "<p>c</p>", "user link");
    // One that is somewhere else is the same one.
    check(
        &format!("{TOC}<p>a</p><p>b</p>"),
        [&format!("{toc}\n\na\n\nb"), &format!("a\n\nb\n\n{toc}")],
        &format!("<p>a</p><p>b</p><p>{TOC}</p>"),
        "",
    );
}

#[test]
fn a_line_that_moves_into_another_part_is_a_loss() {
    let storage = format!("<ul><li>a</li><li>{USER} b</li></ul><p>c</p>");
    check(
        &storage,
        ["- a\n- @k1 b\n\nc", "- a\n\nc\n\n1. @k1 b"],
        "<ul><li>a</li></ul><p>c</p><ol><li>@k1 b</li></ol>",
        "user link",
    );
    let heading = format!("<h2>{TOC}</h2><p>c</p>");
    check(
        &heading,
        ["## [macro toc: maxLevel=2]\n\nc", "c\n\nSee [macro toc: maxLevel=2]"],
        &format!("<p>c</p><p>See {}</p>", new(TOC)),
        "",
    );
}

/// What a change of `storage` to `markdown` loses, and what it removes together with its text.
#[track_caller]
fn check_gone(storage: &str, markdown: &str, [lost, removed]: [&str; 2]) {
    let got = change(storage, markdown);
    assert_eq!([got.lost.to_string(), got.removed.to_string()], [lost, removed], "of {markdown:?}: {}", got.body.text);
}

const RED: &str = r#"<span style="color: red;">DONE</span>"#;
const COMMENT: &str = r#"<ac:inline-comment-marker ac:ref="1">Login works</ac:inline-comment-marker>"#;

#[test]
fn what_is_gone_with_its_text_is_told() {
    let storage = format!("<p>{COMMENT} {RED}</p><p>b</p><p>c d</p>");
    check_gone(&storage, "b\n\nc d", ["", "colour, inline comment"]);
    check_gone(&storage, "b\n\nc d e", ["", "colour, inline comment"]);
    check_gone(&storage, "Login works DONE\n\nc d", ["", ""]);
    let items = format!("<ul><li>a</li><li>{COMMENT}<ul><li>{RED} x</li></ul></li></ul>");
    check_gone(&items, "- a", ["", "colour, inline comment"]);
    let rows = format!(
        "<table><tbody><tr><th>A</th><th>B</th></tr><tr><td>{COMMENT}</td><td style=\"color: red;\">1</td></tr><tr><td>2</td><td>3</td></tr></tbody></table>"
    );
    check_gone(&rows, "| A | B |\n| --- | --- |\n| 2 | 3 |", ["", "colour, inline comment"]);
    // Two of three cells are centred, and the text shows this for the column.
    let row = |align: &str, text: &str| format!("<tr><td style=\"text-align: {align};\">{text}</td></tr>");
    let rows = ["<tr><th>A</th></tr>".to_owned(), row("center", "1"), row("center", "2"), row("right", "3")].concat();
    check_gone(&format!("<table><tbody>{rows}</tbody></table>"), "| A |\n| :-: |\n| 1 |\n| 2 |", ["", "alignment"]);
    let anchor = "<p><ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">n</ac:parameter></ac:structured-macro>a</p><p>b</p>";
    // The Markdown shows an anchor, whether a link goes there or not.
    check_gone(anchor, "a\n\nb", ["", ""]);
    check_gone(anchor, "{#n}a\n\nb [c](#n)", ["", ""]);
}

#[test]
fn what_is_gone_from_a_text_that_is_somewhere_else_is_lost() {
    let storage = format!("<p>{COMMENT} {RED}</p><p>b</p><ul><li>c</li></ul>");
    let all = ["colour, inline comment", ""];
    for text in [
        // The same line, with another word, in a line that was there, in two lines, and in capitals.
        "b\n\n- c\n- Login works DONE",
        "b\n\n- c\n\nLogin works now DONE",
        "b\n\n- c Login works DONE",
        "b\n\n- c\n- Login works\n- DONE it is",
        "b\n\n- c\n\nThe login works: done",
    ] {
        check_gone(&storage, text, all);
    }
    // The line of an image has no words.
    let image = "<ac:image ac:align=\"center\"><ri:attachment ri:filename=\"a b.png\" /></ac:image>";
    let storage = format!("<p>{image}</p><p>b</p><ul><li>c</li></ul>");
    check_gone(&storage, "b\n\n- c", ["", "image layout"]);
    check_gone(&storage, "b\n\n- c\n\n  ![](<attachment:a b.png>)", ["image layout", ""]);
    check_gone(&storage, "b\n\n- c ![](<attachment:a b.png>)", ["image layout", ""]);
    // The colour of a panel is lost with one half of its text.
    let panel = "<ac:structured-macro ac:name=\"panel\"><ac:parameter ac:name=\"bgColor\">red</ac:parameter><ac:rich-text-body><p>a b c</p><p>d e f</p></ac:rich-text-body></ac:structured-macro><p>g</p>";
    check_gone(panel, "g\n\nd e f", ["colour", ""]);
    check_gone(panel, "g", ["", "colour"]);
}

/// The Markdown shows all of such a macro.
#[test]
fn a_macro_that_the_notation_has_in_full_is_no_loss() {
    let storage = format!("<p>a {STATUS} b</p>{TOC}<ul><li>c</li></ul>");
    let [done, toc] = ["[macro status: colour=Green, title=DONE]", "[macro toc: maxLevel=2]"];
    for markdown in [
        "a b\n\n- c".to_owned(),
        "- c".to_owned(),
        format!("a b\n\n- c\n- {toc}\n- {done}"),
        format!("## {done}\n\na\n\n| x |\n| --- |\n| {toc} |"),
        format!("{toc} {done}"),
    ] {
        check_gone(&storage, &markdown, ["", ""]);
        let got = change(&storage, &markdown).body;
        assert_eq!(got.text.matches("<ac:structured-macro").count(), markdown.matches("[macro ").count(), "{markdown}");
        assert!(got.lost.is_empty() && got.new_macros.is_empty(), "{markdown}");
    }
    // Another macro of this name has a body, so the notation is text where it is new.
    let body =
        "<ac:structured-macro ac:name=\"x\"><ac:rich-text-body><p>e</p></ac:rich-text-body></ac:structured-macro>";
    let without =
        "<ac:structured-macro ac:name=\"x\"><ac:parameter ac:name=\"a\">1</ac:parameter></ac:structured-macro>";
    let two = format!("<p>a {without}</p><p>b</p>{body}");
    check_gone(&two, "a\n\nb\n\n[macro x]\n\ne", ["", ""]);
    check_gone(&two, "a\n\nb\n\n- [macro x: a=1]\n\n[macro x]\n\ne", ["macro x", ""]);
    check_gone(&two, "a [macro x: a=1]\n\nb", ["", "macro x"]);
}

/// As `check`, with what is removed together with its text and without a loss.
#[track_caller]
fn check_removed(storage: &str, markdown: &str, want: &str, removed: &str) {
    let got = change(storage, markdown);
    assert_eq!(got.body.text, want, "of {markdown:?}");
    assert_eq!([got.lost.to_string(), got.removed.to_string()], ["", removed], "of {markdown:?}");
}

#[test]
fn a_changed_part_takes_the_place_of_the_one_that_it_has_its_words_of() {
    let marked = "<ac:inline-comment-marker ac:ref=\"1\">Login is slow</ac:inline-comment-marker>";
    let comment = "inline comment";
    let blocks = format!("<p>{marked}</p><p>The cache is <em>full</em></p><p>c</p>");
    check_removed(&blocks, "The cache is *empty*\n\nc", "<p>The cache is <em>empty</em></p><p>c</p>", comment);
    let items = format!("<ul><li>{marked}</li><li class=\"x\">The cache is full</li><li>c</li></ul>");
    check_removed(
        &items,
        "- The cache is empty\n- c",
        "<ul><li class=\"x\">The cache is empty</li><li>c</li></ul>",
        comment,
    );
    let row = |cells: [&str; 2]| format!("<tr><td>{}</td><td>{}</td></tr>", cells[0], cells[1]);
    let table = |rows: &[String]| {
        format!("<table class=\"x\"><tbody><tr><th>A</th><th>B</th></tr>{}</tbody></table>", rows.concat())
    };
    let [one, two, three] = [["1", marked], ["The cache", "is full"], ["3", "c"]].map(row);
    check_removed(
        &table(&[one, two, three.clone()]),
        "| A | B |\n| --- | --- |\n| The cache | is empty |\n| 3 | c |",
        &table(&[row(["The cache", "is empty"]), three]),
        comment,
    );
    // The new part is before the changed one.
    check_piece(
        &blocks,
        ["Login is slow", "A new text\n\nLogin is so slow"],
        [
            "<p><ac:inline-comment-marker ac:ref=\"1\">Login is",
            "<p>A new text</p><p><ac:inline-comment-marker ac:ref=\"1\">Login is so",
        ],
        "",
    );
}

#[test]
fn a_new_text_gets_nothing_of_an_old_one_without_a_common_word() {
    let red = |text: &str| format!("<p style=\"color: red;\">{text}</p>");
    let storage = format!("{}<p>c</p>", red("One two"));
    check(&storage, ["One two", "Three four"], "<p>Three four</p><p>c</p>", "colour");
    check_piece(&storage, ["One two", "One four"], ["two", "four"], "");
    // Without a word there is nothing in common that is gone.
    let row = "<tr><td style=\"color: red;\">-</td><td/></tr>";
    let table = format!("<table><tbody><tr><th>A</th><th>B</th></tr>{row}</tbody></table>");
    check_piece(&table, ["| - |  |", "| 1 | 2 |"], [">-</td><td/>", ">1</td><td>2</td>"], "");
}

#[test]
fn a_macro_line_that_was_copied_is_one_more() {
    let storage = format!("{TOC}<p>a</p>");
    let toc = "[macro toc: maxLevel=2]";
    let got = change(&storage, &format!("{toc}\n\na\n\n{toc}"));
    assert_eq!(got.body.text, format!("{storage}<p>{}</p>", new(TOC)));
    assert_eq!([got.lost.to_string(), got.body.lost.to_string()], ["", ""]);
    // The server has it already.
    assert!(got.body.new_macros.is_empty());
    let new = |got: &Changed| got.body.new_macros.iter().map(|new| new.shown.to_string()).collect::<Vec<_>>();
    // The notation says nothing of a body, so it is for the caller to refuse a new one.
    let storage = "<ac:structured-macro ac:name=\"details\"><ac:rich-text-body><p>b</p></ac:rich-text-body></ac:structured-macro>";
    let got = change(storage, "[macro details]\n\nb\n\n[macro details]");
    assert_eq!(got.body.text, storage.replace("<p>b</p>", "<p>b</p><p>[macro details]</p>"));
    assert_eq!([got.lost.to_string(), got.body.lost.to_string()], ["", "macro details"]);
    assert_eq!(new(&got), ["[macro details]"]);
    let got = change(storage, "b\n\nA [macro details]");
    assert_eq!(got.body.text, "<p>b</p><p>A [macro details]</p>");
    assert_eq!(new(&got), [""; 0]);
    assert_eq!([got.lost.to_string(), got.body.lost.to_string()], ["macro details", ""]);
}

#[test]
fn the_body_of_a_macro_stays_without_the_macro() {
    let storage = "<p>a</p><ac:structured-macro ac:name=\"details\"><ac:rich-text-body><p>b</p><p style=\"color: red;\">c</p></ac:rich-text-body></ac:structured-macro><p>d</p>";
    check_piece(storage, ["b\n", "x\n"], ["<p>b", "<p>x"], "");
    check_piece(storage, ["b\n", "b\n\ne\n"], ["<p>b</p>", "<p>b</p><p>e</p>"], "");
    check_piece(storage, ["[macro details]\n", "[macro details]\n\ne\n"], ["<p>b</p>", "<p>e</p><p>b</p>"], "");
    check(storage, ["[macro details]\n\n", ""], "<p>a</p><p>b</p><p style=\"color: red;\">c</p><p>d</p>", "");
    check(
        storage,
        ["[macro details]\n\nb\n\nc", "b\n\nc\n\ne"],
        "<p>a</p><p>b</p><p style=\"color: red;\">c</p><p>e</p><p>d</p>",
        "",
    );
    check(
        storage,
        ["[macro details]", "[macro x]"],
        "<p>a</p><p><ac:structured-macro ac:name=\"x\" /></p><p>b</p><p style=\"color: red;\">c</p><p>d</p>",
        "macro details",
    );
    // More behind the line would be behind the body.
    let got = change(storage, &read(storage).replace("[macro details]", "[macro details] x"));
    assert_eq!(got.body.text, "<p>a</p><p>[macro details] x</p><p>b</p><p style=\"color: red;\">c</p><p>d</p>");
    assert_eq!(got.lost.to_string(), "macro details");
}

/// `ac:macro-id` is what the server adds, so it shows which parts are the old ones.
#[test]
fn a_macro_changes_by_its_parameters() {
    let of = |parameters: &[(&str, &str)]| {
        let parameter = |(key, value): &(&str, &str)| format!("<ac:parameter ac:name=\"{key}\">{value}</ac:parameter>");
        parameters.iter().map(parameter).collect::<String>()
    };
    let toc = |inside: &str| {
        format!(
            "<p style=\"color: red;\">a <ac:structured-macro ac:name=\"toc\" ac:macro-id=\"1\">{inside}</ac:structured-macro> b</p>"
        )
    };
    let old = toc(&of(&[("maxLevel", "2"), ("type", "a, b&amp;c")]));
    let shown = "maxLevel=2, type=a, b&c";
    for (changed, parameters, asked) in [
        // Added at the end, at the start and between.
        (
            "maxLevel=2, type=a, b&c, minLevel=1",
            &[("maxLevel", "2"), ("type", "a, b&amp;c"), ("minLevel", "1")][..],
            "[macro toc: minLevel=1]",
        ),
        (
            "x=<, maxLevel=2, y=2, type=a, b&c",
            &[("x", "&lt;"), ("maxLevel", "2"), ("y", "2"), ("type", "a, b&amp;c")],
            "[macro toc: x=<, y=2]",
        ),
        // Taken out.
        ("type=a, b&c", &[("type", "a, b&amp;c")], ""),
        ("maxLevel=2", &[("maxLevel", "2")], ""),
        // Another value.
        ("maxLevel=3, type=a, b&c", &[("maxLevel", "3"), ("type", "a, b&amp;c")], "[macro toc: maxLevel=3]"),
        ("maxLevel=2, type=a, c", &[("maxLevel", "2"), ("type", "a, c")], "[macro toc: type=a, c]"),
        ("maxLevel=, type=a, b&c", &[("maxLevel", ""), ("type", "a, b&amp;c")], "[macro toc: maxLevel=]"),
        // Another name.
        ("minLevel=2, type=a, b&c", &[("minLevel", "2"), ("type", "a, b&amp;c")], "[macro toc: minLevel=2]"),
        // The order says nothing.
        ("type=a, b&c, maxLevel=2", &[("maxLevel", "2"), ("type", "a, b&amp;c")], ""),
        ("type=a, b&c, maxLevel=2, x=1", &[("maxLevel", "2"), ("x", "1"), ("type", "a, b&amp;c")], "[macro toc: x=1]"),
    ] {
        let got = change(&old, &read(&old).replace(shown, changed));
        assert_eq!(got.body.text, toc(&of(parameters)), "{changed:?}");
        assert_eq!([got.lost.to_string(), got.body.lost.to_string()], ["", ""], "{changed:?}");
        let now: String = got.body.new_macros.iter().map(|new| new.shown.to_string()).collect();
        let is_known = |new: &NewMacro| new.before.as_ref().is_some_and(|before| before == &["maxLevel", "type"]);
        assert_eq!((now.as_str(), got.body.new_macros.iter().all(is_known)), (asked, true), "{changed:?}");
    }
    // No parameter is left, or there was none. The server stores that as one tag.
    check(&old, [&format!(": {shown}"), ""], &toc(""), "");
    let one = toc("").replace("></ac:structured-macro>", " />");
    check(&one, ["toc", "toc: maxLevel=2, x=1"], &toc(&of(&[("maxLevel", "2"), ("x", "1")])), "");
    let one = toc("<ac:parameter ac:name=\"type\" />");
    check(&one, ["type=", "type=flat"], &toc(&of(&[("type", "flat")])), "");
    // With another name it is another macro, and this is none any more.
    let line = |inside: &str| format!("<p>a {inside} b</p>");
    check(&line(TOC), ["toc: maxLevel=2", "children"], &line("<ac:structured-macro ac:name=\"children\" />"), "");
    check(&line(TOC), ["maxLevel=2", "x"], &line("[macro toc: x]"), "macro toc");
    // Only the one that has changed is another one.
    let more = TOC.replace("\"1\"", "\"2\"").replace(">2<", ">3<");
    let two = line(&format!("{TOC} {more} {STATUS}"));
    check_piece(&two, ["maxLevel=3", "maxLevel=4"], [">3<", ">4<"], "");
    check_piece(&two, ["title=DONE", "title=TODO"], [">DONE<", ">TODO<"], "");
    check_piece(
        &two,
        ["DONE]", "DONE] [macro x]"],
        [STATUS, &format!("{STATUS} <ac:structured-macro ac:name=\"x\" />")],
        "",
    );
}

#[test]
fn what_the_notation_cannot_have_stays_next_to_a_changed_parameter() {
    let tree = |inside: &str| {
        format!(
            "<p>a</p><p><ac:structured-macro ac:name=\"pagetree\" ac:macro-id=\"1\">{inside}</ac:structured-macro></p>"
        )
    };
    let root = "<ac:parameter ac:name=\"root\"><ac:link><ri:page ri:content-title=\"A\" /></ac:link></ac:parameter>";
    let sort = "<ac:parameter ac:name=\"sort\">x</ac:parameter>";
    let storage = tree(&format!("{root}{sort}"));
    let link = "root=[A](https://wiki.example/display/DOC/A)";
    for (from, to, want) in [
        ("sort=x", "sort=y", format!("{root}{}", sort.replace('x', "y"))),
        (", sort=x", "", root.to_owned()),
        ("sort=x", "sort=x, b=1", format!("{root}{sort}<ac:parameter ac:name=\"b\">1</ac:parameter>")),
        ("root=", "b=1, root=", format!("<ac:parameter ac:name=\"b\">1</ac:parameter>{root}{sort}")),
        (&format!("{link}, "), "", sort.to_owned()),
    ] {
        check(&storage, [from, to], &tree(&want), "");
    }
    // Another page needs an element that the notation does not have.
    let markdown = read(&storage).replace("/DOC/A", "/DOC/B");
    let got = change(&storage, &markdown);
    assert_eq!(got.lost.to_string(), "macro pagetree", "{}", got.body.text);

    let details = "<ac:structured-macro ac:name=\"details\" ac:macro-id=\"1\"><ac:parameter ac:name=\"id\">x</ac:parameter><ac:rich-text-body><p style=\"color: red;\">b</p></ac:rich-text-body></ac:structured-macro><p>c</p>";
    check_piece(details, ["id=x", "id=y"], [">x<", ">y<"], "");
    check_piece(
        details,
        ["id=x", "id=x, hidden=true"],
        ["x</ac:parameter>", "x</ac:parameter><ac:parameter ac:name=\"hidden\">true</ac:parameter>"],
        "",
    );
    check_piece(details, [": id=x", ""], ["<ac:parameter ac:name=\"id\">x</ac:parameter>", ""], "");
}

#[test]
fn a_new_macro_goes_into_its_place() {
    let red = "<p style=\"color: red;\">a b</p>";
    let done = "[macro status: colour=Green, title=DONE]";
    check_piece(red, ["a b", &format!("a {done} b")], ["a b", &format!("a {STATUS} b")], "");
    check_piece(red, ["a b", &format!("a b\n\n{done}")], ["b</p>", &format!("b</p><p>{STATUS}</p>")], "");
    let row = |cells: &str| format!("<tr>{cells}</tr>");
    let cell = |text: &str| format!("<td>{text}</td>");
    let rows = row(&(cell("a") + &cell(STATUS)));
    let table = format!("<table><tbody>{}{rows}</tbody></table>", row("<th>x</th><th>y</th>"));
    let todo = "| b | [macro status: title=TODO] |";
    let new = row(&(cell("b")
        + &cell(
            "<ac:structured-macro ac:name=\"status\"><ac:parameter ac:name=\"title\">TODO</ac:parameter></ac:structured-macro>",
        )));
    check_piece(&table, [" |\n| a", &format!(" |\n{todo}\n| a")], ["</th></tr>", &format!("</th></tr>{new}")], "");
    let got = change(&table, &format!("{}\n{todo}", read(&table)));
    let new: Vec<_> = got.body.new_macros.iter().map(|new| (new.shown.to_string(), new.before.is_none())).collect();
    assert_eq!(new, [("[macro status: title=TODO]".to_owned(), true)]);
}

/// `\\[macro …]` is a text and `[macro …]` a macro, which only the backslash tells.
#[test]
fn a_text_like_a_macro_becomes_one_without_its_backslash() {
    let red = |inside: &str| format!("<p style=\"color: red;\">a {inside} b</p>");
    let done = "[macro status: colour=Green, title=DONE]";
    let row = |cell: &str| format!("<table><tbody><tr><td>a</td><td>{cell}</td></tr></tbody></table>");
    for storage in [
        format!("<p>{done}</p><p>x</p>"),
        red(done),
        format!("<h2>{done}: x</h2>"),
        format!("<ul><li>{done}</li></ul>"),
        row(done),
    ] {
        let macros = storage.replace(done, STATUS);
        let [text, notation] = [&format!("\\{done}"), done];
        check(&storage, [text, notation], &macros, "");
        check(&macros, [notation, text], &storage, "");
        let got = change(&storage, &read(&macros)).body;
        let new: Vec<_> = got.new_macros.iter().map(|new| (new.shown.to_string(), new.before.is_none())).collect();
        assert_eq!(new, [(done.to_owned(), true)], "{storage}");
        assert!(change(&macros, &read(&storage)).body.new_macros.is_empty(), "{storage}");
    }
    // One of each. A macro that is a line of its own moves.
    let [text, toc] = ["[macro toc: maxLevel=2]", &new(TOC)];
    let [was, is] = [(text, TOC), (toc, text)].map(|(a, b)| format!("<p>{a} and {b}</p>"));
    check(&was, [&format!("\\{text} and {text}"), &format!("{text} and \\{text}")], &is, "");
    let [was, is] = [(text, TOC), (TOC, text)].map(|(a, b)| format!("<p>{a}</p><p>{b}</p>"));
    check(&was, [&format!("\\{text}\n\n{text}"), &format!("{text}\n\n\\{text}")], &is, "");
    // A new item next to it.
    check(
        "<ul><li>[macro x]</li></ul>",
        ["\\[macro x]", "\\[macro x]\n- b"],
        "<ul><li>[macro x]</li><li>b</li></ul>",
        "",
    );
    // What another macro has that the notation cannot have stays.
    let kept = "<ac:structured-macro ac:name=\"x\"><ac:parameter ac:name=\"a\">b]</ac:parameter></ac:structured-macro>";
    let [was, is] = ["[macro x]", "<ac:structured-macro ac:name=\"x\" />"].map(|x| format!("<p>{x}</p><p>{kept}</p>"));
    check(&was, ["\\[macro x]", "[macro x]"], &is, "");
    // The value of the new macro is what the notation has, and not what was stored.
    let one = |value: &str| {
        format!(
            "<p>a <ac:structured-macro ac:name=\"x\" ac:macro-id=\"1\"><ac:parameter ac:name=\"a\">{value}</ac:parameter></ac:structured-macro></p>"
        )
    };
    check(&one(" b"), ["\\[macro x: a= b]", "[macro x: a=b]"], &one("b"), "");
    check(&one("b\nc"), ["\\[macro x: a=b c]", "[macro x: a=b c]"], &one("b c"), "");
    // One with a body cannot be made by the notation.
    let details = "<ac:structured-macro ac:name=\"details\"><ac:rich-text-body><p>b</p></ac:rich-text-body></ac:structured-macro>";
    let storage = format!("<p>[macro details]</p>{details}");
    let got = change(&storage, &read(&storage).replace("\\[", "["));
    assert_eq!((got.body.text, got.body.lost.to_string()), (storage, "macro details".to_owned()));
    assert_eq!(got.lost.to_string(), "");
}

#[test]
fn callouts_and_quotes_change_inside() {
    let storage = format!(
        "<ac:structured-macro ac:name=\"info\"><ac:parameter ac:name=\"icon\">false</ac:parameter><ac:parameter ac:name=\"title\">T t</ac:parameter><ac:rich-text-body><p>a</p><p>{USER}</p></ac:rich-text-body></ac:structured-macro>"
    );
    check_piece(&storage, ["a", "b"], ["<p>a", "<p>b"], "");
    check_piece(&storage, ["T t", "T u"], ["T t", "T u"], "");
    // Only the body can have a title with a style.
    let got = change(&storage, &read(&storage).replace("T t", "**U**"));
    assert_eq!(
        got.body.text,
        "<ac:structured-macro ac:name=\"info\"><ac:rich-text-body><p><strong><strong>U</strong></strong></p><p>a</p><p>@k1</p></ac:rich-text-body></ac:structured-macro>"
    );
    assert_eq!(got.lost.to_string(), "user link");
}

#[test]
fn items_change_one_by_one() {
    let storage = format!("<ul class=\"x\"><li>a</li><li>{USER} b<ul><li style=\"color: red;\">c</li></ul></li></ul>");
    check_piece(&storage, ["- a", "- x"], ["a<", "x<"], "");
    check_piece(&storage, ["- a", "- a\n- x"], ["<li>a</li>", "<li>a</li><li>x</li>"], "");
    check_piece(&storage, ["  - c", "  - c\n  - d"], ["c</li>", "c</li><li>d</li>"], "");
    check_piece(&storage, ["- a\n", ""], ["<li>a</li>", ""], "");
    let ordered = "<ol><li>a</li></ol><p>x</p><ol start=\"2\"><li><p>b</p></li><li>c</li></ol>";
    check_piece(ordered, ["b", "d"], ["b", "d"], "");
}

#[test]
fn tasks_keep_their_numbers() {
    let task = |id: u32, state: &str, body: &str| {
        format!(
            "<ac:task>\n<ac:task-id>{id}</ac:task-id>\n<ac:task-status>{state}</ac:task-status>\n<ac:task-body>{body}</ac:task-body>\n</ac:task>"
        )
    };
    let (a, b) = (task(4, "incomplete", &format!("a {USER}")), task(2, "complete", "b"));
    let storage = format!("<ac:task-list>\n{a}\n{b}\n</ac:task-list>");
    check_piece(&storage, ["- [ ] a", "- [x] a"], ["incomplete", "complete"], "");
    let new = "<ac:task><ac:task-id>5</ac:task-id><ac:task-status>incomplete</ac:task-status><ac:task-body>c</ac:task-body></ac:task>";
    check_piece(&storage, ["- [x] b", "- [ ] c\n- [x] b"], [&a, &format!("{a}{new}")], "");
    check_piece(&storage, ["- [x] b", "- [x] b\n- [ ] c"], [&b, &format!("{b}{new}")], "");
}

#[test]
fn rows_and_cells_change_one_by_one() {
    let storage = format!(
        "<table class=\"wrapped\"><colgroup><col/><col/></colgroup><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td><p>1</p></td><td style=\"color: red;\">{USER}</td></tr><tr><td><ul><li>2</li><li>3</li></ul></td><td/></tr></tbody></table>"
    );
    check_piece(&storage, ["| 1 |", "| 5 |"], ["<p>1", "<p>5"], "");
    check_piece(&storage, ["- 3 |  |", "- 3 | x |"], ["<td/>", "<td>x</td>"], "");
    check_piece(&storage, ["- 3 |", "- 4 |"], ["3", "4"], "");
    check_piece(&storage, ["| 1 |", "| 0 | 0 |\n| 1 |"], ["<tbody>", "<tbody><tr><td>0</td><td>0</td></tr>"], "");
    check_piece(&storage, ["| B |", "| C |"], [">B<", ">C<"], "");
    // Another number of columns is another table.
    let got = change(&storage, "| A |\n| --- |\n| 1 |");
    assert_eq!(got.body.text, "<table><thead><tr><th>A</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table>");
    assert_eq!(got.lost.to_string(), "colour, list in a table cell, user link");
}

#[test]
fn a_new_line_in_a_cell_is_not_put_into_an_item() {
    let cell = |content: &str| format!("<table><tbody><tr><th>A</th></tr><tr><td>{content}</td></tr></tbody></table>");
    let list = "list in a table cell";
    for (content, from, to) in [
        ("<ul><li>a</li><li>b</li></ul>", "- b", "- b<br>- n"),
        ("<ul><li>a</li><li>b</li></ul>", "- a", "- a<br>more"),
        ("<ol><li><p>a</p></li><li><p>b</p></li></ol>", "2. b", "2. n<br>3. b"),
        ("<ul><li>a<ul><li>b</li></ul></li></ul>", "- b", "- b<br>- n"),
        (
            "<ac:task-list><ac:task><ac:task-id>1</ac:task-id><ac:task-status>incomplete</ac:task-status><ac:task-body>a</ac:task-body></ac:task></ac:task-list>",
            "a |",
            "a<br>- [ ] n |",
        ),
    ] {
        let storage = cell(content);
        let got = change(&storage, &read(&storage).replacen(from, to, 1));
        assert!(got.lost.to_string().starts_with(list), "{to}: {} of {}", got.lost, got.body.text);
    }
    // Behind the list a line is a line.
    let storage = cell("<ul><li>a</li></ul><p>b</p>");
    check_piece(&storage, ["<br>b", "<br>b<br>c"], ["b</p>", "b<br />c</p>"], "");
    // An item that is a block of its own can have one too.
    check_piece("<ul><li>a</li></ul>", ["- a", "- a\n  b"], ["a<", "a<br />b<"], "");
}

#[test]
fn a_row_that_shares_a_cell_with_another_one_stays_with_it() {
    let storage = "<table><tbody><tr><th>A</th><th>B</th></tr><tr><td rowspan=\"2\">1</td><td>2</td></tr><tr><td>3</td></tr></tbody></table>";
    check_piece(storage, ["| 3 |", "| 4 |"], ["3", "4"], "");
    check(
        storage,
        ["|  | 3 |", "| 5 | 3 |"],
        "<table><tbody><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr><tr><td>5</td><td>3</td></tr></tbody></table>",
        "merged cell",
    );
}

#[test]
fn a_cell_that_is_bold_as_a_whole_can_get_other_text() {
    let storage = "<table><tbody><tr><th>A</th><th>B</th></tr><tr><th>1</th><td>2</td></tr></tbody></table>";
    check_piece(storage, ["**1**", "**5**"], ["1", "5"], "");
    check_piece(storage, ["**1**", "**1** or"], ["<th>1</th>", "<td><strong>1</strong> or</td>"], "");
}

#[test]
fn code_changes_in_its_macro() {
    let storage = "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">sh</ac:parameter><ac:parameter ac:name=\"title\">T</ac:parameter><ac:parameter ac:name=\"linenumbers\">true</ac:parameter><ac:plain-text-body><![CDATA[ls]]></ac:plain-text-body></ac:structured-macro>";
    check_piece(storage, ["ls", "ls ]]>"], ["ls", "ls ]]]]><![CDATA[>"], "");
    check_piece(storage, ["**T**", "**U**"], [">T<", ">U<"], "");
    let got = change(storage, "```sh\nls\n```");
    assert_eq!(got.lost.to_string(), "code title");
}

#[test]
fn lines_without_an_element_do_not_become_one() {
    check(
        "<ac:layout-cell>a<h2>b</h2>c</ac:layout-cell>",
        ["## b\n\n", ""],
        "<ac:layout-cell>a<p>c</p></ac:layout-cell>",
        "",
    );
}

#[test]
fn anchors_and_links_to_headings_stay_valid() {
    let anchor = |name: &str| {
        format!(
            "<ac:structured-macro ac:name=\"anchor\" ac:macro-id=\"2\"><ac:parameter ac:name=\"\">{name}</ac:parameter></ac:structured-macro>"
        )
    };
    let link = |to: &str| format!("<p>{USER} <ac:link ac:anchor=\"{to}\"><ac:link-body>x</ac:link-body></ac:link></p>");
    // No link goes to the anchor, so it is text in Markdown.
    let storage = format!("<h2>{}A b</h2>{}", anchor("n"), link("Ab"));
    check_piece(&storage, ["}A b\n", "}A b\n\nc\n"], ["</h2>", "</h2><p>c</p>"], "");
    let got = change(&storage, "### {#n}A b\n\nc");
    assert_eq!(got.body.text, format!("<h3>{}A b</h3><p>c</p>", anchor("n").replace(" ac:macro-id=\"2\"", "")));
}

/// The change of `storage` to `markdown` is `want`, breaks the links to `broken` and does nothing else.
#[track_caller]
fn check_broken(storage: &str, markdown: &str, want: &str, broken: &[&str]) {
    let got = change(storage, markdown);
    assert_eq!(got.body.text, want, "of {markdown:?}");
    assert_eq!([got.lost, got.removed, got.body.lost].map(|lost| lost.to_string()), [""; 3], "of {markdown:?}");
    assert_eq!(Vec::from_iter(got.broken_links), broken, "of {markdown:?}");
}

#[test]
fn a_link_stays_when_its_heading_or_anchor_goes() {
    let anchor =
        "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">n</ac:parameter></ac:structured-macro>";
    let link = |to: &str| format!("<p>{USER} <ac:link ac:anchor=\"{to}\"><ac:link-body>x</ac:link-body></ac:link></p>");
    let storage = format!("<h2>A b</h2>{}<p>c</p>", link("Ab"));
    assert_eq!(read(&storage), "## A b\n\n@k1 [x](<#A b>)\n\nc");
    check_broken(&storage, "## A c\n\n@k1 [x](<#A b>)\n\nc", &storage.replace("A b", "A c"), &["A b"]);
    check_broken(&storage, "@k1 [x](<#A b>)\n\nc", &format!("{}<p>c</p>", link("Ab")), &["A b"]);
    // With a change of its line too.
    let red = "<h2>A</h2><p><ac:link ac:anchor=\"A\"><ac:link-body>x</ac:link-body></ac:link> b</p>";
    check_broken(
        red,
        "## B\n\n*[x](#A)* b",
        "<h2>B</h2><p><em><ac:link ac:anchor=\"A\"><ac:link-body>x</ac:link-body></ac:link></em> b</p>",
        &["A"],
    );
    let marked = format!("<p>{anchor}a</p>{}", link("n"));
    check_broken(&marked, "a\n\n@k1 [x](#n)", &format!("<p>a</p>{}", link("n")), &["n"]);
    // One that went nowhere before stays, and that is nothing new.
    let nowhere = "<p><ac:link ac:anchor=\"No where\"><ac:link-body>x</ac:link-body></ac:link> b</p>";
    let want = "<p><em><ac:link ac:anchor=\"No where\"><ac:link-body>x</ac:link-body></ac:link></em> b</p>";
    check_broken(nowhere, "*[x](<#No where>)* b", want, &[]);
    let with_heading = format!("{nowhere}<h1>No where</h1>");
    check_broken(nowhere, "[x](<#No where>) b\n\n# No where", &with_heading, &[]);
    // A new one that goes nowhere is a text.
    let got = change(&storage, &read(&storage).replace("\nc", "\nc [y](#z)"));
    assert_eq!(got.body.text, storage.replace(">c<", ">c y<"));
    assert_eq!((got.body.lost.to_string().as_str(), got.broken_links.len()), ("link to a missing heading", 0));
}

#[test]
fn a_link_stays_as_it_is_in_a_line_that_is_converted() {
    let link = |inside: &str, text: &str| format!("<ac:link{inside}<ac:link-body>{text}</ac:link-body></ac:link>");
    let page = link("><ri:page ri:content-title=\"B c\" />", "see <em>it</em>");
    let place = link(" ac:anchor=\"d\"><ri:page ri:space-key=\"X\" ri:content-title=\"B\" />", "there");
    let file = "<ac:link><ri:attachment ri:filename=\"a.pdf\" /><ac:plain-text-link-body><![CDATA[a.pdf]]></ac:plain-text-link-body></ac:link>";
    let relative = "<a class=\"x\" href=\"/x?a=1&amp;b=2\">rel</a>";
    let storage = format!("<p>{page}, {place}, {file} and {relative}</p><p>c</p>");
    let [see, there] =
        ["[see *it*](https://wiki.example/display/DOC/B+c)", "[there](https://wiki.example/display/X/B#d)"];
    let line = format!("{see}, {there}, [a.pdf](attachment:a.pdf) and [rel](https://wiki.example/x?a=1&b=2)");
    assert_eq!(read(&storage), format!("{line}\n\nc"));
    // Another style is no change inside of a text, so the line is converted.
    check_piece(&storage, [" and ", " **and** "], [" and ", " <strong>and</strong> "], "");
    let strong = format!("<strong>{page}</strong>");
    check_piece(&storage, [see, &format!("**{see}**")], [&page, &strong], "");
    // So it does in a new line, but another text or target makes another link.
    check_piece(&storage, ["\n\nc", &format!("\n\n{see}\n\nc")], ["<p>c", &format!("<p>{page}</p><p>c")], "");
    let other = "<a href=\"https://wiki.example/display/DOC/B+c\">other</a>";
    check_piece(&storage, ["see *it*", "other"], [&page, other], "");
    // The code around the link is in the text of the link in Markdown.
    let code = "<p>a <code><a class=\"x\" href=\"https://b.example\">b</a></code></p>";
    let want = "<p><em>a</em> <a href=\"https://b.example\"><code>b</code></a></p>";
    check(code, ["a", "*a*"], want, "");
}

#[test]
fn footnotes_go_to_the_end() {
    let storage = format!(
        "<ac:layout><ac:layout-section><ac:layout-cell><p>a</p><p>{USER}</p></ac:layout-cell></ac:layout-section></ac:layout>"
    );
    let got = change(&storage, "a[^1]\n\n@k1\n\n[^1]: note");
    assert!(
        got.body.text.contains(&format!("<p>{USER}</p></ac:layout-cell></ac:layout-section></ac:layout><hr /><ol>")),
        "{}",
        got.body.text
    );
    assert_eq!(read(&got.body.text), "a[^1]\n\n@k1\n\n[^1]: note");
    let next = change(&got.body.text, "a[^1]\n\nb\n\n@k1\n\n[^1]: note");
    assert_eq!(next.body.text, got.body.text.replace("<p><ac:link><ri:user", "<p>b</p><p><ac:link><ri:user"));
}

#[test]
fn an_element_that_would_change_a_new_block_goes() {
    let storage = "<p style=\"text-decoration: underline;\"><ol><li style=\"color: red;\">a</li></ol>b</p>";
    let got = change(storage, &format!("{}\n\nc", read(storage)));
    assert_eq!(got.body.text, "<ol><li><u>a</u></li></ol><p><u>b</u></p><p>c</p>");
    assert_eq!(got.lost.to_string(), "colour");
}

#[test]
fn a_body_that_is_not_converted_is_replaced_as_a_whole() {
    let got = change("<p>&unknown;</p>", "a");
    assert_eq!(got.body.text, "<p>a</p>");
    assert_eq!(got.lost.to_string(), "all of it, as it is not converted: unknown entity &unknown;");
}

#[test]
fn large_bodies_take_no_long_time() {
    let words = |count: usize, word: &str| (0..count).map(|i| format!("{word}{} ", i % 7)).collect::<String>();
    let rows = |count: usize, word: &str| (0..count).map(|i| format!("| {word}{i} | b |\n")).collect::<String>();
    let bodies = [
        (format!("<p>{}</p>", words(50_000, "a")), words(50_000, "b")),
        (words(5_000, "a").replace(' ', "<p>x</p>"), words(5_000, "b").replace(' ', "\n\n")),
        (words(5_000, "a").replace(' ', "<p>x</p>"), words(5_000, "x\n\na")),
        (
            format!("<table><tbody>{}</tbody></table>", "<tr><td>a</td><td>b</td></tr>".repeat(5_000)),
            format!("|  |  |\n| --- | --- |\n{}", rows(5_000, "a")),
        ),
        ("<div>".repeat(200) + "a" + &"</div>".repeat(200), "b".to_owned()),
    ];
    for (storage, markdown) in bodies {
        let base = base();
        let old = Stored { storage: &storage, base: &base, space: "DOC", attachment: &|_| None, users: &|_| None };
        let took = time(|| {
            change_storage(&old, &markdown, &|_| None, &|_| None, &Macros::new(), &THEME).expect("a body");
        });
        assert!(took < Duration::from_secs(8), "{took:?} for {}", &storage[..40]);
    }
}

/// The change of a body whose Markdown has the names of `USERS`, the users that the body then does not mention yet, and
/// the keys whose names were asked for.
fn change_named(storage: &str, edit: &dyn Fn(&str) -> String) -> (Changed, Vec<String>) {
    let name = |key: &str| USERS.iter().find(|(known, _)| *known == key).map(|(_, name)| (*name).to_owned());
    let (base, macros) = (base(), Macros::new());
    let text = storage_to_markdown(storage, &base, "DOC", &|_| None, &macros, &name, &UNSTYLED).expect("Markdown").text;
    let asked = RefCell::new(Vec::new());
    let users = |key: &str| {
        asked.borrow_mut().push(key.to_owned());
        name(key)
    };
    let old = Stored { storage, base: &base, space: "DOC", attachment: &|_| None, users: &users };
    let got = change_storage(&old, &edit(&text), &|_| None, &|_| None, &macros, &UNSTYLED).expect("a body");
    (got, asked.into_inner())
}

const USERS: [(&str, &str); 3] = [("k1", "kim"), ("k2", "lee"), ("k3", "park")];

#[test]
fn a_mention_is_of_the_user_and_not_of_the_name() {
    let user = |key: &str| format!("<ac:link><ri:user ri:userkey=\"{key}\" /></ac:link>");
    let (kim, lee, gone) = (user("k1"), user("k2"), user("k9"));
    let red = |content: &str| format!("<p style=\"color: red;\">{content}</p>");
    let storage = format!(
        "<h2>By {kim}</h2>{}{}<p><ac:link ac:anchor=\"By [~kim]\"><ac:link-body>up</ac:link-body></ac:link></p><p>e</p>",
        red(&format!("a {kim} b")),
        red(&format!("c {lee}, {gone}")),
    );
    let by_name = |name: &str| format!("<ac:link><ri:user ri:username=\"{name}\" /></ac:link>");
    for (from, to, old, new, users) in [
        ("", "", "", String::new(), &[][..]),
        // Another block, the line of a mention, and another form of the same one.
        ("\n\ne", "\n\nf", "<p>e", "<p>f".to_owned(), &[]),
        ("a [~kim] b", "a [~kim] f", " b</p>", " f</p>".to_owned(), &[]),
        ("a [~kim]", "f [~kim]", ">a <", ">f <".to_owned(), &[]),
        ("[~kim] b", "[~userkey:k1] f", " b</p>", " f</p>".to_owned(), &[]),
        // Words and mentions next to a mention.
        ("[~kim] b", "[~kim], b", " b</p>", ", b</p>".to_owned(), &[]),
        ("9]", "9] f", &gone, format!("{gone} f"), &[]),
        ("[~lee],", "[~lee], [~kim],", &format!("{lee},"), format!("{lee}, {kim},"), &[]),
        ("[~kim] b", "[~kim] b [~park]", " b</p>", format!(" b {}</p>", by_name("park")), &["park"]),
    ] {
        let edit = |text: &str| if from.is_empty() { text.to_owned() } else { text.replacen(from, to, 1) };
        let (got, asked) = change_named(&storage, &edit);
        assert_eq!(got.body.text, storage.replacen(old, &new, 1), "{from:?} is {to:?}");
        assert_eq!(got.lost.to_string(), "", "{from:?} is {to:?}");
        let new: Vec<_> = got.body.users.iter().filter(|name| !name.starts_with("userkey:")).collect();
        assert_eq!(new, users, "{from:?} is {to:?}");
        let asked: std::collections::HashSet<_> = asked.iter().collect();
        assert!(asked.len() <= 3, "{asked:?}");
    }

    // A title that is only a text has no key in it.
    let (got, _) = change_named(&storage, &|text| format!("{text}\n\n> [!expand] By [~kim]\n> a"));
    assert!(got.body.text.contains(">By [~kim]</ac:parameter>"), "{}", got.body.text);

    // A line that is written anew keeps who is there already, and what is new has a name.
    let (got, asked) = change_named(&storage, &|text| text.replace("a [~kim] b", "[~park] **a** [~kim]"));
    assert!(
        got.body.text.contains(&red(&format!("{} <strong>a</strong> {kim}", by_name("park")))),
        "{}",
        got.body.text
    );
    assert_eq!(asked, ["k1", "k2", "k9"], "each is asked for once");
    assert!(got.body.users.contains("park") && !got.body.users.contains("kim"), "{:?}", got.body.users);
}

#[test]
fn a_text_without_names_asks_for_none() {
    let storage = "<p style=\"color: red;\">a <ac:link><ri:user ri:userkey=\"k1\" /></ac:link></p><p>b</p>";
    for to in ["c", "`[~kim]`", "\\[~kim]", "[~userkey:k1]", "[~userkey:k2]"] {
        let markdown = read(storage).replace("\n\nb", &format!("\n\n{to}"));
        let base = base();
        let users: &dyn Fn(&str) -> Option<String> = &|key| panic!("asks for {key}");
        let old = Stored { storage, base: &base, space: "DOC", attachment: &|_| None, users };
        let got = change_storage(&old, &markdown, &|_| None, &|_| None, &Macros::new(), &UNSTYLED).expect("a body");
        assert!(got.body.text.starts_with(&storage[..storage.len() - "<p>b</p>".len()]), "{}", got.body.text);
        assert_eq!(got.lost.to_string(), "");
    }
    // A name that the body has itself needs no key, and is not new.
    let storage = "<p>a <ac:link><ri:user ri:username=\"kim\" /></ac:link></p>";
    let (got, asked) = change_named(storage, &|text| text.replace("a ", "**b** "));
    assert_eq!(got.body.text, storage.replace("a ", "<strong>b</strong> "));
    assert_eq!((got.body.users.len(), asked.len()), (0, 0));
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nold";

/// The Markdown as `storage_to_markdown` gives it with the files, and what a change of it gives. Counts the attachments
/// that were asked for.
fn change_saved(
    storage: &str,
    files: &HashMap<&str, Vec<u8>>,
    edit: &dyn Fn(String) -> String,
    local: &[u8],
) -> (Changed, Vec<String>) {
    let base = base();
    let file = |name: &str| files.get(name).map(|content| File { path: name.to_owned(), content });
    let saved =
        storage_to_markdown(storage, &base, "DOC", &file, &Macros::new(), &|_| None, &UNSTYLED).expect("Markdown");
    let asked = RefCell::new(Vec::new());
    let attachment = |name: &str| {
        asked.borrow_mut().push(name.to_owned());
        files.get(name).cloned()
    };
    let old = Stored { storage, base: &base, space: "DOC", attachment: &attachment, users: &|_| None };
    let got = change_storage(&old, &edit(saved.text), &|_| Some(local.to_vec()), &|_| None, &Macros::new(), &UNSTYLED);
    (got.expect("a body"), asked.into_inner())
}

#[test]
fn an_image_of_a_saved_text_stays_the_attachment() {
    let storage =
        "<p><ac:image ac:align=\"left\"><ri:attachment ri:filename=\"screenshot.png\" /></ac:image></p><p>a</p>";
    let files = HashMap::from([("screenshot.png", PNG.to_vec())]);
    let edit = |text: String| text.replace("\n\na", "\n\nc");
    let (same, asked) = change_saved(storage, &files, &edit, PNG);
    assert_eq!(same.body.text, storage.replace("<p>a", "<p>c"));
    assert!(same.lost.is_empty() && same.body.images.is_empty());
    assert_eq!(asked, ["screenshot.png"]);
    // The file has changed since, so it is another image.
    let (changed, _) = change_saved(storage, &files, &|text| text, b"\x89PNG\r\n\x1a\nnew");
    let [image] = &changed.body.images[..] else { panic!("one image") };
    assert_eq!(
        changed.body.text,
        format!("<p><ac:image><ri:attachment ri:filename=\"{}\" /></ac:image></p><p>a</p>", image.name)
    );
    assert_eq!(changed.lost.to_string(), "image layout");
}

#[test]
fn an_image_of_atldc_is_known_by_its_name() {
    let draw = |_: &CodeBlock| None;
    let written =
        markdown_to_storage("![](a.png)", &|_| Some(PNG.to_vec()), &draw, &Macros::new(), &UNSTYLED).expect("a body");
    let files = HashMap::from([(written.images[0].name.as_str(), PNG.to_vec())]);
    let (got, asked) = change_saved(&written.text, &files, &|text| text + "\n\nb", PNG);
    assert_eq!(got.body.text, format!("{}<p>b</p>", written.text));
    assert!(got.body.images.is_empty() && asked.is_empty());
}

#[test]
fn a_diagram_stays_in_both_forms_of_the_text() {
    let block = |text: &str| CodeBlock { info: "mermaid".to_owned(), text: text.to_owned() };
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"></svg>";
    let svg = with_source(svg, &block("a --> b\n")).expect("an SVG");
    let storage =
        "<p style=\"text-align: right;\"><ac:image><ri:attachment ri:filename=\"d.svg\" /></ac:image></p><p>a</p>";
    let files = HashMap::from([("d.svg", svg.into_bytes())]);
    let (got, _) = change_saved(storage, &files, &|text| text.replace("\n\na", "\n\nb"), PNG);
    assert_eq!(got.body.text, storage.replace("<p>a", "<p>b"));
    assert!(got.lost.is_empty() && got.body.images.is_empty());
    let got = change(storage, &read(storage).replace("\n\na", "\n\nb"));
    assert_eq!(got.body.text, storage.replace("<p>a", "<p>b"));
}
