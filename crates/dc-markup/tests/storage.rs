//! Markdown to the storage format of Confluence.
//!
//! Confluence 9.2.31 kept the bodies of `storage.json` as they are, or wrote them itself.

mod common;

use std::collections::HashMap;
use std::time::Duration;

use dc_markup::{Body, CodeBlock, File, Image, Macros, markdown_to_storage, source, storage_to_markdown};
use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::Event;
use serde::Deserialize;
use url::Url;

use common::{THEME, UNSTYLED, time};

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
        let got = markdown_to_storage(
            &case.markdown,
            &|path| case.files.get(path).cloned().map(String::into_bytes),
            &|_| None,
            &Macros::new(),
            &UNSTYLED,
        )
        .expect("storage format");
        let Case { name, storage, lost, images, .. } = case;
        let got_images: Vec<_> = got
            .images
            .into_iter()
            .map(|image| (image.name, String::from_utf8_lossy(&image.content).into_owned()))
            .collect();
        if (&got.text, &got.lost.to_string(), &got_images) != (storage, lost, images) {
            wrong += &format!(
                "\n{name}\n  want {storage}\n       lost: {lost}\n       {images:?}\n  got  {}\n       lost: {}\n       {got_images:?}\n",
                got.text, got.lost
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The first bytes of an image decide, and not its name.
#[test]
fn an_image_of_pixels_is_attached_by_its_content() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#;
    for (path, content, ending, media_type) in [
        ("a.png", &b"\x89PNG\r\n\x1a\n\xff"[..], "png", "image/png"),
        ("a.jpg", b"\xff\xd8\xff\xe0", "jpg", "image/jpeg"),
        ("a.JPEG", b"\xff\xd8\xff\xe1", "jpg", "image/jpeg"),
        ("a.gif", b"GIF87a", "gif", "image/gif"),
        ("a.gif", b"GIF89a", "gif", "image/gif"),
        ("a.webp", b"RIFF\x04\0\0\0WEBP", "webp", "image/webp"),
        ("a.bmp", b"BM\x36\0\0\0\0\0\0\0", "bmp", "image/bmp"),
        ("a.png", b"\xff\xd8\xff\xe0", "jpg", "image/jpeg"),
        ("a.svg", b"GIF89a", "gif", "image/gif"),
        ("a.png", svg.as_bytes(), "svg", "image/svg+xml"),
    ] {
        for width in ["", "|30"] {
            let read = |asked: &str| (asked == format!("img/{path}")).then(|| content.to_owned());
            let got =
                markdown_to_storage(&format!("![b{width}](img/{path})"), &read, &|_| None, &Macros::new(), &UNSTYLED)
                    .expect("storage format");
            let [image] = &got.images[..] else { panic!("{path}: {} images", got.images.len()) };
            assert!(image.name.starts_with("a-") && image.name.ends_with(&format!(".{ending}")), "{}", image.name);
            assert_eq!((&*image.media_type, &image.content[..]), (media_type, content));
            // Only an SVG can have no size of its own.
            let width = match (width, ending) {
                ("", "svg") => " ac:width=\"300\"",
                ("", _) => "",
                _ => " ac:width=\"30\"",
            };
            let image = format!("<ri:attachment ri:filename=\"{}\" />", image.name);
            assert_eq!(got.text, format!("<p><ac:image ac:alt=\"b\"{width}>{image}</ac:image></p>"));
            assert!(got.lost.is_empty(), "{}", got.lost);
        }
    }
}

/// Each file is shown with and without the limits of the theme.
#[test]
fn a_large_image_without_a_width_gets_one_that_fits_a_page() {
    let png = |width: u32, height: u32| {
        [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..], &width.to_be_bytes(), &height.to_be_bytes()].concat()
    };
    let svg = |attributes: &str| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {attributes}/>").into_bytes();
    for (content, plain, themed) in [
        (png(2560, 1440), None, Some(1000)),
        (png(1170, 2532), None, Some(400)),
        (png(1000, 1200), None, Some(667)),
        // What fits is as large as it is, and only an SVG needs a width for that.
        (png(1000, 800), None, None),
        (png(300, 3000), None, None),
        (svg("width=\"300.2\" height=\"3000\""), Some(301), Some(301)),
        (svg("width=\"2000\" height=\"500\""), Some(2000), Some(1000)),
        (svg("width=\"100%\" viewBox=\"-8 -8 1500 3000\""), Some(1500), Some(400)),
        (svg("width=\"1500\" viewBox=\"0,0,1,2\""), Some(1500), Some(400)),
        (svg("height=\"9\" viewBox=\"0 0 1200 600\""), Some(1200), Some(1000)),
        (svg("width=\"1200\""), Some(1200), Some(1000)),
        (svg("height=\"4000\""), Some(300), Some(300)),
    ] {
        for (theme, width) in [(&*UNSTYLED, plain), (&*THEME, themed)] {
            for (written, width) in [("", width), ("|2000", Some(2000))] {
                let write = |markdown: String| {
                    let read = |_: &str| Some(content.clone());
                    markdown_to_storage(&markdown, &read, &|_| None, &Macros::new(), theme)
                        .expect("storage format")
                        .text
                };
                let got = write(format!("![a{written}](a.png)"));
                let got = got.split_once("ac:width=\"").map(|(_, rest)| rest.split('"').next().expect("a width"));
                let shown = String::from_utf8_lossy(&content);
                assert_eq!(got.map(|got| got.parse().expect("a number")), width, "{shown} {written}");
            }
        }
    }
}

/// A browser copies an image in the size of the file, so the file is larger than the image is on the page.
#[test]
fn a_drawing_is_twice_as_large_as_it_is_shown() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let block = "```a\nb\n```";
    for (attributes, large, plain, themed) in [
        (
            "viewBox=\"-8 -8 378.2 75.5\" width=\"378.2\" height=\"75.5\" id='\"'",
            "viewBox=\"-8 -8 378.2 75.5\" id='\"' width=\"756.4\" height=\"151\"",
            "379",
            "379",
        ),
        (
            "width=\"100%\" viewBox=\"0 0 1500 600\"",
            "viewBox=\"0 0 1500 600\" width=\"3000\" height=\"1200\"",
            "1500",
            "1000",
        ),
        // Drawn in twice the size already.
        (
            "width=\"40\" height=\"20\" viewBox=\"0 0 20 10\"",
            "width=\"40\" height=\"20\" viewBox=\"0 0 20 10\"",
            "20",
            "20",
        ),
        // Nothing would say how large these are meant to be.
        ("width=\"40\" height=\"30\"", "width=\"40\" height=\"30\"", "40", "40"),
        ("width=\"40\" viewBox=\"0 0 20 10\"", "width=\"40\" viewBox=\"0 0 20 10\"", "40", "40"),
    ] {
        let svg = |attributes: &str| {
            format!("<!-- <svg> --><svg xmlns=\"http://www.w3.org/2000/svg\" {attributes}><g/></svg>")
        };
        for (theme, width) in [(&*UNSTYLED, plain), (&*THEME, themed)] {
            let draw = |_: &CodeBlock| Some(Ok(svg(attributes)));
            let got = markdown_to_storage(block, &|_| None, &draw, &Macros::new(), theme).expect("storage format");
            assert!(got.text.contains(&format!("ac:width=\"{width}\"")), "{attributes}: {}", got.text);
            let [Image { name, content, .. }] = &got.images[..] else { panic!("{} images", got.images.len()) };
            let file = String::from_utf8(content.clone()).expect("text");
            let start = svg(large).replace("<g/></svg>", "");
            assert!(file.starts_with(&start), "{file}\nwant {start}");

            // The page and the file give the block, and the file alone the image in its size.
            let read = |_: &str| Some(File { path: name.clone(), content });
            let back = storage_to_markdown(&got.text, &base, "DEV", &read, &Macros::new(), &|_| None, theme)
                .expect("Markdown");
            assert_eq!((&*back.text, &*back.lost.to_string()), (block, ""), "{attributes}");
            let image = format!("a ![]({name})");
            let again = markdown_to_storage(&image, &|_| Some(content.clone()), &|_| None, &Macros::new(), theme);
            assert!(again.expect("storage format").text.contains(&format!("ac:width=\"{width}\"")), "{attributes}");
        }
    }
}

/// draw.io, its extensions and the plugins of Obsidian know a file with a diagram inside by the end of its name.
#[test]
fn a_file_of_draw_io_keeps_the_end_of_its_name() {
    let (svg, png) = (&br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#[..], &b"\x89PNG\r\n\x1a\n\xff"[..]);
    for (path, content, start, end) in [
        ("img/net.drawio.svg", svg, "net-", ".drawio.svg"),
        ("net.drawio.png", png, "net-", ".drawio.png"),
        ("구조-v1.2.DRAWIO.SVG", svg, "구조-v1-2-", ".drawio.svg"),
        (".Drawio.Png", png, "image-", ".drawio.png"),
        // The content still decides the last ending.
        ("net.drawio.svg", png, "net-", ".drawio.png"),
        ("net.drawio.png", svg, "net-", ".drawio.svg"),
        ("net.drawio.svg", b"\xff\xd8\xff\xe0", "net-", ".jpg"),
        // Written before.
        ("net-0123456789abcdef.drawio.svg", svg, "net-", ".drawio.svg"),
        ("net-drawio-0123456789abcdef.svg", svg, "net-drawio-", ".svg"),
        // Other names.
        ("net.drawio.jpg", svg, "net-drawio-", ".svg"),
        ("net.drawio.v2.svg", svg, "net-drawio-v2-", ".svg"),
        ("drawio.svg", svg, "drawio-", ".svg"),
        ("net-drawio.svg", svg, "net-drawio-", ".svg"),
        ("net.drawio.svg/a.svg", svg, "a-", ".svg"),
    ] {
        let read = |asked: &str| (asked == path).then(|| content.to_owned());
        let got = markdown_to_storage(&format!("![]({path})"), &read, &|_| None, &Macros::new(), &UNSTYLED)
            .expect("storage format");
        let [Image { name, .. }] = &got.images[..] else { panic!("{path}: {} images", got.images.len()) };
        let hash = name.strip_prefix(start).and_then(|name| name.strip_suffix(end));
        let is_hash = |hash: &str| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        assert!(hash.is_some_and(is_hash), "{path} becomes {name}");
        assert!(got.text.contains(&format!("<ri:attachment ri:filename=\"{name}\" />")), "{}", got.text);
        // The file that is saved from the server has the name of the attachment.
        let again = markdown_to_storage(
            &format!("![]({name})"),
            &|_| Some(content.to_owned()),
            &|_| None,
            &Macros::new(),
            &UNSTYLED,
        );
        assert_eq!(&again.expect("storage format").images[0].name, name, "{path}");
    }
}

#[test]
fn a_file_that_is_no_image_is_named_as_lost() {
    for content in [&b""[..], b"\x89PNG", b"root:x:0:0", b"BMW is a car", b"RIFF\x04\0\0\0WAVE", b"II*\0", b"<html/>"] {
        let got =
            markdown_to_storage("![a](a.png)", &|_| Some(content.to_owned()), &|_| None, &Macros::new(), &UNSTYLED)
                .expect("storage format");
        let lost = "image a.png not readable as an image";
        assert_eq!((got.images.len(), &*got.text, &*got.lost.to_string()), (0, "<p>a</p>", lost), "{content:?}");
    }
}

/// A file is read only if its name is one of an image.
#[test]
fn no_other_file_is_asked_for() {
    for path in ["a.tiff", "a.ico", "a.avif", "a.pdf", "a", "png", "/a.png", "C:/a.png", "%2Fa.png", "file:///a.png"] {
        let ask = |asked: &str| panic!("asks for {asked}");
        assert!(
            markdown_to_storage(&format!("![b]({path})"), &ask, &|_| None, &Macros::new(), &UNSTYLED)
                .expect("storage format")
                .images
                .is_empty()
        );
    }
}

const DRAWN: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 40 9\"><title>가</title></svg>";

/// Draws the language `dot`, but not what has a `!`.
fn draw(block: &CodeBlock) -> Option<Result<String, String>> {
    let is_wrong = block.text.contains('!');
    (block.language() == "dot").then(|| if is_wrong { Err("line 1".to_owned()) } else { Ok(DRAWN.to_owned()) })
}

#[test]
fn a_code_block_can_be_a_macro() {
    let macros = Macros::from([("puml".to_owned(), "plant\"uml".to_owned()), ("dot".to_owned(), "graph".to_owned())]);
    let markdown = "```puml\n가 -> b & <c> ]]>\n\n  d\n```\n\n- a\n\n  ```dot\n  !\n  ```\n\n```java\ne\n```";
    let got = markdown_to_storage(markdown, &|_| None, &draw, &macros, &UNSTYLED).expect("storage format");
    let macro_of = |name: &str, body: &str| {
        let body = format!("<ac:plain-text-body><![CDATA[{body}]]></ac:plain-text-body>");
        format!("<ac:structured-macro ac:name=\"{name}\">{body}</ac:structured-macro>")
    };
    let first = macro_of("plant&quot;uml", "가 -> b & <c> ]]]]><![CDATA[>\n\n  d");
    let java = "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">java</ac:parameter>";
    let expected = format!("{first}<ul><li><p>a</p>{}</li></ul>{java}", macro_of("graph", "!"));
    assert!(got.text.starts_with(&expected), "{}", got.text);
    assert_eq!(got.macros, macros.into_values().collect());
    assert!(got.lost.is_empty() && got.images.is_empty(), "{}", got.lost);
}

#[test]
fn a_code_block_can_be_an_image() {
    let markdown = "```dot x=\"1\"\na -> b\n```\n\n- c\n\n  ~~~dot x=\"1\"\n  a -> b\n  ~~~\n- ```dot\n  d\n  ```";
    let got = markdown_to_storage(markdown, &|_| None, &draw, &Macros::new(), &UNSTYLED).expect("storage format");
    let [first, second] = &got.images[..] else { panic!("{} images", got.images.len()) };
    let blocks = [first, second].map(|image| source(&image.content).expect("source"));
    let block = |info: &str, text: &str| CodeBlock { info: info.to_owned(), text: text.to_owned() };
    assert_eq!(blocks, [block("dot x=\"1\"", "a -> b\n"), block("dot", "d\n")]);
    let shown = |image: &Image| {
        assert!(image.name.starts_with("dot-") && image.name.ends_with(".svg"), "{}", image.name);
        assert_eq!(image.media_type, "image/svg+xml");
        let file = format!("<ri:attachment ri:filename=\"{}\" />", image.name);
        format!("<ac:image ac:alt=\"가\" ac:width=\"40\">{file}</ac:image>")
    };
    let (first, second) = (shown(first), shown(second));
    let list = format!("<ul><li><p>c</p><p>{first}</p></li><li><p>{second}</p></li></ul>");
    assert_eq!(got.text, format!("<p>{first}</p>{list}"));
    assert_eq!(got.lost.to_string(), "code block option (2)");
}

#[test]
fn a_drawn_code_block_stands_alone() {
    for (markdown, text) in [
        ("> [!tip] ~~~dot\n> a", ""),
        ("> [!other]\n> ```dot\n> a\n> ```", "a\n"),
        ("> [!other]\n> [^1]: x\n>\n> ```dot\n> a\n> ```", "a\n"),
        ("\u{1} x\n\n```\u{1} dot\na\n```", "a\n"),
        ("- [ ]\n  ```dot\n  a\n  ```\n- b", "a\n"),
        ("1. [x]\n\n   ```dot\n   a\n   ```", "a\n"),
    ] {
        let got = markdown_to_storage(markdown, &|_| None, &draw, &Macros::new(), &UNSTYLED).expect("storage format");
        let [image] = &got.images[..] else { panic!("{} images: {}", got.images.len(), got.text) };
        let block = source(&image.content).expect("source");
        assert_eq!((&*block.info, &*block.text), ("dot", text));
        assert!(got.text.contains("<p><ac:image "), "{}", got.text);
    }
}

#[test]
fn a_code_block_that_cannot_be_drawn_stays_one() {
    let got = markdown_to_storage("```dot\n!\n```\n\n```c\n!\n```", &|_| None, &draw, &Macros::new(), &UNSTYLED)
        .expect("storage format");
    let undrawn =
        markdown_to_storage("```dot\n!\n```\n\n```c\n!\n```", &|_| None, &|_| None, &Macros::new(), &UNSTYLED)
            .expect("storage format");
    assert_eq!((got.images.len(), got.text), (0, undrawn.text));
    let added = got.lost.to_string().replace(&undrawn.lost.to_string(), "");
    assert!(added.contains("dot block at line 1 not drawn: line 1"), "{}", got.lost);

    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\">\n\n<g>\n</g></svg>";
    let markdown = format!("a {svg} b {svg}\n\n> {}\n>\n> - ```dot\n>   !\n", svg.replace('\n', "\n> "));
    for markdown in [markdown.replace('\n', "\r\n"), markdown] {
        let got = markdown_to_storage(&markdown, &|_| None, &draw, &Macros::new(), &UNSTYLED).expect("storage format");
        assert_eq!(got.images.len(), 1, "{}", got.text);
        assert!(got.lost.to_string().contains("dot block at line 14 not drawn"), "{}", got.lost);
    }

    let broken =
        markdown_to_storage("```dot\na\n```", &|_| None, &|_| Some(Ok("<svg>".to_owned())), &Macros::new(), &UNSTYLED);
    let broken = broken.expect("storage format");
    assert!(
        broken.images.is_empty() && broken.lost.to_string().contains("dot block at line 1 not drawn: broken SVG"),
        "{}",
        broken.lost
    );
}

/// Graphviz writes such an instruction for its attribute `stylesheet`. A page shows the image without the styles.
#[test]
fn the_stylesheet_of_an_svg_is_lost() {
    let file = "<?xml-stylesheet href=\"a.css\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let got = markdown_to_storage("![](a.svg)", &|_| Some(file.into()), &|_| None, &Macros::new(), &UNSTYLED)
        .expect("storage format");
    assert_eq!((got.images.len(), got.lost.to_string().as_str()), (1, "SVG external reference"));
}

/// The Markdown of a body, and the body that this Markdown gives.
fn again(storage: &str) -> (String, String) {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let markdown = storage_to_markdown(storage, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &UNSTYLED)
        .expect(storage)
        .text;
    let body =
        markdown_to_storage(&markdown, &|_| None, &|_| None, &Macros::new(), &UNSTYLED).expect("storage format").text;
    (markdown, body)
}

/// The style is on each inline code, changes nothing else, and is not lost when the page is read.
#[test]
fn inline_code_has_the_style_of_the_theme() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("storage.json")).expect("cases");
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let tag = "<code style=\"background-color: var(--ds-background-neutral, #F1F2F4); padding: 2.0px 4.0px;\">";
    let mut styled = 0;
    for Case { name, markdown, .. } in cases.iter().filter(|case| !case.markdown.contains("<mark>")) {
        let write =
            |theme| markdown_to_storage(markdown, &|_| None, &|_| None, &Macros::new(), theme).expect("storage format");
        let read = |storage: &str| {
            let got = storage_to_markdown(storage, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &THEME)
                .expect(storage);
            (got.text, got.lost.to_string())
        };
        let (plain, themed) = (write(&UNSTYLED), write(&THEME));
        styled += themed.text.matches(tag).count();
        assert_eq!(themed.text, plain.text.replace("<code>", tag), "{name}");
        assert_eq!(themed.lost.to_string(), plain.lost.to_string(), "{name}");
        assert_eq!(read(&themed.text), read(&plain.text), "{name}: {}", themed.text);
    }
    assert!(styled > 10, "only {styled} codes have a style");
}

/// Without the colour of normal text the page looks the same.
#[test]
fn the_colour_of_normal_text_is_no_loss() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    for (style, lost) in [
        ("color: var(--ds-text,#333333);", ""),
        ("Color : VAR( --ds-text , #707070 )", ""),
        ("color: var(--ds-text)", ""),
        ("color: rgb(0,0,0);", ""),
        ("color: black;", ""),
        ("color: rgb(51, 51, 51);", ""),
        ("color: #172B4D;", ""),
        ("color: var(--ds-text-subtle,#44546f);", "colour"),
        ("color: var(--ds-text-accent-gray,#44546f);", "colour"),
        ("color: rgb(112,112,112);", "colour"),
        ("color: rgb(0,0,1);", "colour"),
        ("background-color: var(--ds-text,#172b4d);", "colour"),
        ("color: rgb(0,0,0); background-color: rgb(0,0,0);", "colour"),
        ("color: var(--ds-text,#172b4d); font-size: 9px;", "text size"),
    ] {
        let storage = format!("<p>a <span style=\"{style}\">b</span></p>");
        let got = storage_to_markdown(&storage, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &THEME)
            .expect("Markdown");
        assert_eq!((got.text.as_str(), got.lost.to_string().as_str()), ("a b", lost), "{style}");
    }
}

#[test]
fn a_highlight_is_a_style_of_the_theme() {
    let yellow = "<span style=\"background-color: var(--ds-background-accent-yellow-subtlest, #FFF7D6);\">";
    let grey = "<code style=\"background-color: var(--ds-background-neutral, #F1F2F4); padding: 2.0px 4.0px;\">";
    let base = Url::parse("https://wiki.example.com").expect("URL");
    for (markdown, storage) in [
        ("a <mark>b</mark>", format!("<p>a {yellow}b</span></p>")),
        ("<mark>`a` **b**</mark>c", format!("<p>{yellow}{grey}a</code> <strong>b</strong></span>c</p>")),
        ("- <mark>a</mark>", format!("<ul><li>{yellow}a</span></li></ul>")),
    ] {
        let got = markdown_to_storage(markdown, &|_| None, &|_| None, &Macros::new(), &THEME).expect("storage format");
        assert_eq!((got.text, got.lost.to_string()), (storage.clone(), String::new()), "{markdown}");
        let back = storage_to_markdown(&storage, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &THEME)
            .expect("Markdown");
        assert_eq!((back.text.as_str(), back.lost.to_string().as_str()), (markdown, ""), "{storage}");
    }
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
    "entities",
    "html-attributes",
    "html-comment",
    "html-details-in-a-line",
    "html-dropped-content",
    "html-heading",
    "html-image-that-is-text",
    "image-other-schemes",
    "image-width-in-other-places",
    "svg-that-is-text",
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
        if got != want || is_same && SPACES.contains(&name.as_str()) {
            wrong += &format!("\n{name}\n  want {want}\n  got  {got}\n  from {markdown:?}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

const BLOCKS: &[&str] = &[
    "<p>가</p>",
    "<p>\u{3000}가\u{3000}<strong>\u{3000}나</strong> \u{3000}다</p>",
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
    "<blockquote><p><a href=\"https://x.y/\"><ac:image ac:alt=\"a\"><ri:attachment ri:filename=\"a.png\" /></ac:image></a> b</p></blockquote>",
    "<blockquote><p><a href=\"https://x.y/\"><ac:image ac:alt=\"a\" ac:width=\"9\"><ri:attachment ri:filename=\"a.png\" /></ac:image></a><br />b</p></blockquote>",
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
                // Without a language the server colours code as Java, so it gets one.
                let is_stable = again(&got).0.replace("```text", "```") == markdown.replace("```text", "```");
                if !is_stable || comparable(&got) != comparable(&storage) {
                    wrong += &format!("\n  want {storage}\n  got  {got}\n  from {markdown:?}\n");
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Confluence and GitHub number the headings of one text in their own ways, and count other characters as text.
#[test]
fn links_go_to_the_same_heading_again() {
    let link =
        |anchor: &str| format!("<p><ac:link ac:anchor=\"{anchor}\"><ac:link-body>x</ac:link-body></ac:link></p>");
    let anchor =
        "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">p-1</ac:parameter></ac:structured-macro>";
    let mut wrong = String::new();
    for (headings, target) in [
        (format!("<h2>가</h2><h2>가 나</h2><h2>{anchor}가 나</h2>{}", link("p-1")), "가 나.1"),
        ("<h2>⚠️ 주의</h2>".repeat(2), "⚠️ 주의.1"),
        ("<h2>Cafe\u{301} ½ a_b‿c·d</h2>".repeat(3), "Cafe\u{301} ½ a_b‿c·d.2"),
        ("<h2>a-1</h2><h2>a</h2><h2>a</h2>".to_owned(), "a.1"),
        ("<h2>a</h2><h2>a</h2><h2>a-1</h2><h2>a-1-1</h2>".to_owned(), "a-1"),
        ("<h2>!</h2>".repeat(2), "!.1"),
    ] {
        let storage = headings + &link(target);
        let (markdown, got) = again(&storage);
        if got != storage {
            wrong += &format!("\n  want {storage}\n  got  {got}\n  from {markdown:?}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// A relative URL of a page is one on the server. In Markdown it would be a file of the one who writes the page again.
/// An image that is not of the web is text.
#[test]
fn a_relative_url_does_not_become_a_file() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    for (image, markdown) in [
        (
            "<ac:image><ri:url ri:value=\"../private/plan.svg\" /></ac:image>",
            "![](https://wiki.example.com/private/plan.svg)",
        ),
        ("<img src=\"../private/plan.svg\" />", "![](https://wiki.example.com/private/plan.svg)"),
        ("<img src=\"file:///private/plan.svg\" />", "[image file:///private/plan.svg]"),
        ("<img src=\"C:\\private\\plan.svg\" />", "[image C:\\private\\plan.svg]"),
    ] {
        let read = storage_to_markdown(image, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &UNSTYLED)
            .expect("Markdown");
        assert_eq!(read.text, markdown);
        let written = markdown_to_storage(&read.text, &|_| Some("<svg/>".into()), &|_| None, &Macros::new(), &UNSTYLED)
            .expect("storage format");
        assert!(written.images.is_empty(), "{}", written.text);
    }
}

/// What a reader sees of a body: each character with its formats, each other thing, and where blocks start and end.
fn shown(storage: &str) -> Vec<String> {
    let mut shown: Vec<String> = Vec::new();
    let mut formats: Vec<String> = Vec::new();
    let mut is_apart = false;
    let mut reader = Reader::from_str(storage);
    loop {
        let event = reader.read_event().expect("well-formed");
        let text = match &event {
            Event::Text(text) => text.xml10_content().into_owned(),
            Event::CData(text) => text.xml10_content().into_owned(),
            Event::GeneralRef(entity) => {
                unescape(&format!("&{};", entity.xml10_content())).expect("entity").into_owned()
            }
            Event::Eof => return shown,
            _ => String::new(),
        };
        for c in text.chars() {
            if c.is_whitespace() {
                is_apart = true;
                continue;
            }
            if std::mem::take(&mut is_apart) && !shown.last().is_none_or(|last| last.starts_with('<')) {
                shown.push(" ".to_owned());
            }
            let mut formats = formats.clone();
            formats.sort();
            formats.dedup();
            shown.push(format!("{c} {}", formats.join(" ")));
        }
        let (tag, is_start, is_end) = match &event {
            Event::Start(tag) => (tag.as_ref(), true, false),
            Event::Empty(tag) => (tag.as_ref(), true, true),
            Event::End(tag) => (tag.as_ref(), false, true),
            _ => continue,
        };
        let name = tag.split(' ').next().unwrap_or_default();
        let is_format =
            matches!(name, "strong" | "em" | "del" | "u" | "sub" | "sup" | "small" | "code" | "a" | "ac:link");
        if is_format {
            if is_start {
                formats.push(tag.to_owned());
            }
            if is_end {
                formats.pop();
            }
        } else if is_start && matches!(name, "ac:image" | "ri:attachment" | "ri:url") {
            if std::mem::take(&mut is_apart) && !shown.last().is_none_or(|last| last.starts_with('<')) {
                shown.push(" ".to_owned());
            }
            shown.push(format!("{tag} {}", formats.join(" ")));
        } else if name != "ac:image" && !matches!(name, "ri:attachment" | "ri:url") {
            is_apart = false;
            // A break at the end of a block does not show, and one at the start is dropped.
            if name == "br" && shown.last().is_none_or(|last| last.starts_with('<') && last != "<br>") {
                continue;
            }
            while name != "br" && shown.last().is_some_and(|last| last == "<br>") {
                shown.pop();
            }
            shown.push(if is_start { format!("<{name}>") } else { format!("</{name}>") });
        }
    }
}

/// Texts that are no Markdown, each with what stands for a character that XML does not take.
const TEXTS: &[&str] = &[
    "*a*",
    "**a**",
    "***a***",
    "*",
    "* a",
    "_a_",
    "__a__",
    "~~a~~",
    "~a~",
    "~~a~b~~",
    "`a`",
    "``a``",
    "a`b`c",
    "\\",
    "\\*",
    "\\\\",
    "a\\",
    "a\\\\*b*",
    "[a](b)",
    "[a](https://x.y/)",
    "[a](&lt;b c&gt;)",
    "[a](b \"c\")",
    "[a][b]",
    "[ ] a",
    "[x] a",
    "[ ]",
    "[a]: b",
    "[a]: https://x.y/",
    "[a]: &lt;b&gt;",
    "[^1]",
    "[^1]: a",
    "![a](b)",
    "![x](../a.svg)",
    "!",
    "[macro a]",
    "[macro toc: a=1]",
    "[!info] a",
    "[!info]",
    "!info] a",
    "&lt;b&gt;a&lt;/b&gt;",
    "&lt;a&gt;",
    "&lt;br&gt;",
    "&lt;br/&gt;",
    "&lt;T&gt;",
    "&lt;!-- a --&gt;",
    "&lt;!-- a",
    "&lt;?a?&gt;",
    "&lt;div&gt;",
    "&lt;/div&gt;",
    "&lt;script&gt;",
    "&lt;https://x.y/&gt;",
    "&lt;a@x.y&gt;",
    "&lt;svg/&gt;",
    "&lt;svg&gt;&lt;/svg&gt;",
    "&lt;img src=\"https://x.y/a.png\"/&gt;",
    "&amp;amp;",
    "&amp;lt;",
    "&amp;copy;",
    "&amp;#35;",
    "&amp;#x23;",
    "&amp;#0;",
    "&amp;#9999999;",
    "# a",
    "#",
    "###### a",
    "a #",
    "a ##",
    "- a",
    "-",
    "+ a",
    "* a",
    "1. a",
    "1) a",
    "2. a",
    "2026. a",
    "1234567890. a",
    "1.",
    "&gt; a",
    "&gt;",
    "&gt;a",
    "---",
    "- - -",
    "***",
    "___",
    "===",
    "=",
    "--",
    "--- | ---",
    "|---|",
    ":-:",
    "|",
    "a | b",
    "a\\|b",
    "a\\\\|b",
    "```",
    "```a",
    "~~~",
    "{#b}",
    "https://x.y/",
    "https://x.y/a_b*c",
    "(https://x.y/)",
    "ftp://x.y/",
    "www.x.y",
    "a@x.y",
    "a.b-c@x-y.z.w",
    "mailto:a@x.y",
    ":tick:",
    "a](b",
    "a]b",
    "a]",
    "a[b",
    "[a",
    "a [1]",
    "|300",
    "a|300",
    "300",
    "a|300x200",
    "300x200",
    "\"a\" 'b' (c)",
    "*a&lt;b&gt;*c&lt;/b&gt;",
    "a*b_c~d`e[f]g",
    "** a **",
    "*가*나",
    "_가_나",
    "(*a*)b",
    "**(a)**b",
];

/// Where a text can be, with `{}` for it.
const PLACES: &[&str] = &[
    "<p>{}</p>",
    "<p>가 {} 나</p>",
    "<p>가{}나</p>",
    "<p>a{}b</p>",
    "<p>가<br />{}</p>",
    "<p>가 {}<br />나</p>",
    "<p>{}<br />{}</p>",
    "<p>{} {}</p>",
    "<h2>{}</h2>",
    "<ul><li>{}</li><li>{} 가</li></ul>",
    "<ol><li><p>가</p><p>{}</p></li></ol>",
    "<ac:task-list><ac:task><ac:task-id>1</ac:task-id><ac:task-status>incomplete</ac:task-status><ac:task-body>{}</ac:task-body></ac:task></ac:task-list>",
    "<blockquote><p>{}</p></blockquote>",
    "<blockquote><p><a href=\"https://x.y/z\">{}</a>{}</p></blockquote>",
    "<p>{}<code>{}</code></p>",
    "<table><thead><tr><th>{}</th></tr></thead><tbody><tr><td>{}</td></tr></tbody></table>",
    "<table><tbody><tr><td>{}<br />{}</td><td>가 {} 나</td></tr></tbody></table>",
    "<p>가 <strong>{}</strong> 나</p>",
    "<p><em>{}</em>나<del>{}</del></p>",
    "<p><strong>가</strong>{}<em>나</em></p>",
    "<p><u>{}</u><code>`</code>{}</p>",
    "<p><a href=\"https://x.y/z\">{}</a>{}</p>",
    "<p>{}<a href=\"https://x.y/z\">가 {}</a></p>",
    "<p><code>{}</code></p>",
    "<table><thead><tr><th>가</th></tr></thead><tbody><tr><td><code>{}</code></td></tr></tbody></table>",
    "<ac:structured-macro ac:name=\"info\"><ac:parameter ac:name=\"title\">{}</ac:parameter><ac:rich-text-body><p>{}</p></ac:rich-text-body></ac:structured-macro>",
    "<p>{}</p><p><ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">a</ac:parameter></ac:structured-macro></p><p><ac:link ac:anchor=\"a\"><ac:link-body>{}</ac:link-body></ac:link></p>",
    "<p>{}<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">fnref-1</ac:parameter></ac:structured-macro><ac:link ac:anchor=\"fn-1\"><ac:link-body><sup>[1]</sup></ac:link-body></ac:link>{}<br /><ac:link ac:anchor=\"fn-1\"><ac:link-body><sup>[1]</sup></ac:link-body></ac:link>{}</p><hr /><ol><li><p><ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">fn-1</ac:parameter></ac:structured-macro>{} <ac:link ac:anchor=\"fnref-1\"><ac:link-body>↩</ac:link-body></ac:link></p></li></ol>",
];

/// The same in an attribute.
const ATTRIBUTES: &[&str] = &[
    "<p>가 <ac:image ac:alt=\"{}\"><ri:attachment ri:filename=\"a.png\" /></ac:image></p>",
    "<p><ac:image ac:alt=\"{}\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image><br />{}</p>",
    "<p><ac:image ac:alt=\"{}\" ac:title=\"{}\" ac:width=\"9\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image></p>",
    "<table><tbody><tr><td><ac:image ac:alt=\"{}\" ac:title=\"{}\"><ri:attachment ri:filename=\"{}\" /></ac:image></td></tr></tbody></table>",
    "<p><ac:link><ri:attachment ri:filename=\"{}\" /><ac:link-body>가</ac:link-body></ac:link> <a href=\"https://x.y/?a={}\">{}</a></p>",
];

/// Whatever a text looks like, a page that is read and written again shows it as before.
#[test]
fn text_of_a_page_stays_text() {
    let mut wrong = String::new();
    for text in TEXTS {
        for (place, is_attribute) in PLACES.iter().map(|p| (p, false)).chain(ATTRIBUTES.iter().map(|p| (p, true))) {
            let text = if is_attribute { text.replace('"', "&quot;") } else { (*text).to_owned() };
            let storage = place.replace("{}", &text);
            let (markdown, got) = again(&storage);
            // A URL has no space.
            if shown(&got.replace("%20", " ")) != shown(&storage) {
                wrong += &format!("\n  want {storage}\n  got  {got}\n  from {markdown:?}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Texts in a paragraph that need no backslash.
const PLAIN: &[&str] = &[
    "snake_case",
    "a * b",
    "2*3",
    "a[0]",
    "[a] b",
    "[a][b]",
    "[x] a",
    "1.5",
    "C#",
    "C++",
    "#a",
    "a #",
    "10~20",
    "~10",
    "10 ~ 20 ~ 30",
    "~a~",
    "R&D",
    "a &b;",
    "x < y",
    "a<b",
    "a <- b",
    "List<T>",
    "<이름>",
    "<-- a",
    "a > b",
    "a|b",
    "a: b",
    ":tick:",
    "a!",
    "(a)",
    "\\ a",
    "C:\\dir\\a",
    "\\d+",
    "a - b",
    "-a",
    "-1",
    "+1",
    "=a",
    "~/a",
    "$a",
    "50%",
    "`",
    "a`b",
    "http://",
    "a@b",
    "@a",
    "www.",
    "1 + 1 = 2",
    "\"a\"",
    "'a'",
    "가_나_다",
    "{a}",
    "[macro a b]",
    "x^2",
    "file.name_a_b.txt",
];

#[test]
fn text_has_no_backslash_that_it_does_not_need() {
    let wrong: Vec<_> = PLAIN
        .iter()
        .map(|text| (*text, again(&format!("<p>{}</p>", quick_xml::escape::escape(*text))).0))
        .filter(|(text, markdown)| text != markdown)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

const TOC: &str = "<ac:structured-macro ac:name=\"toc\" />";
const KIM: &str = "<ac:link><ri:user ri:username=\"kim\" /></ac:link>";
const LINK: &str = "<a href=\"https://x.y/\">https://x.y/</a>";

/// What gets a backslash, and where.
#[test]
fn a_backslash_is_before_what_starts_a_mark() {
    for (storage, markdown) in [
        ("<p>a *b* c</p>", r"a \*b* c"),
        ("<p>_a_ __b__</p>", r"\_a_ \_\_b__"),
        ("<p>__init__.py</p>", r"\_\_init__.py"),
        ("<p>[a](b)</p>", r"[a\](b)"),
        ("<p>![x](../a.svg)</p>", r"![x\](../a.svg)"),
        ("<p>[macro toc](b)</p>", r"\[macro toc\](b)"),
        (
            "<p>[macro toc] [macro toc](b c) [macro toc: a=b, c=d]</p>",
            r"\[macro toc] \[macro toc](b c) \[macro toc: a=b, c=d]",
        ),
        // Behind a real one, only what would make a link of it.
        (&format!("<p>{TOC}(b) {TOC}(b c)</p>"), "[macro toc](b) [macro toc](b c)"),
        (&format!("<p>{TOC}(#b) {TOC}(#b c)</p>"), r"[macro toc]\(#b) [macro toc](#b c)"),
        (
            &format!("<p>{TOC}({LINK}) {TOC}({LINK} b) {TOC}(b {LINK})</p>"),
            r"[macro toc]\(https://x.y/) [macro toc](https://x.y/ b) [macro toc](b https://x.y/)",
        ),
        // Without the link of the second one, the first has the end of one.
        (&format!("<p>{KIM}(#b{KIM}(#c)</p>"), r"[~kim]\(#b[~kim]\(#c)"),
        (
            "<p>[macro toc: a] [macro toc: a=`] [macro toc: a=&lt;b&gt;] [macro toc</p>",
            "[macro toc: a] [macro toc: a=`] [macro toc: a=\\<b>] [macro toc",
        ),
        // The backslash in it would make it one.
        (
            "<p>[macro toc: a=[macro b][c]] [macro toc: a=[~b]] [macro toc: a=[b](c)]] d</p>",
            r"[macro toc: a=\[macro b][c]] \[macro toc: a=\[~b]] \[macro toc: a=[b\](c)]] d",
        ),
        ("<p>[macro toc: a=<b>b</b>]</p>", r"\[macro toc: a=**b**]"),
        ("<p>[macro toc: a=<a href=\"https://x.y/\">b</a>]</p>", "[macro toc: a=[b](https://x.y/)]"),
        ("<p># a</p>", r"\# a"),
        ("<p>1. a</p>", r"1\. a"),
        ("<p>2026. 9. 1</p>", r"2026\. 9. 1"),
        ("<p>- a</p>", r"\- a"),
        ("<p>a<br />---</p>", "a\n\\---"),
        ("<p>a<br />2. b</p>", "a\n2. b"),
        ("<p>&lt;b&gt;a&lt;/b&gt;</p>", r"\<b>a\</b>"),
        ("<p>R&amp;amp;D</p>", r"R\&amp;D"),
        ("<p>a@x.y, www.x.y, https://x.y</p>", r"a\@x.y, www\.x.y, https\://x.y"),
        ("<p>10~20<br />30~40 <strong>a</strong> 5~6</p>", "10~20\n30~40 **a** 5~6"),
        ("<p>5*3<br />4*2</p>", "5\\*3\n4*2"),
        ("<p>&lt;T&gt;</p>", "<T>"),
        ("<p>i &lt; n, i &lt;n 이다 -&gt; b, &lt;your name&gt;</p>", "i < n, i <n 이다 -> b, <your name>"),
        ("<p>&lt;<code>a</code>&gt; &lt;1<code>a@x.y&gt;</code></p>", "<`a`> \\<1`a@x.y>`"),
        ("<blockquote><p>[!a] b</p></blockquote>", r"> \[!a] b"),
        ("<blockquote><p><a href=\"https://x.y/\">!a</a></p></blockquote>", r"> [\!a](https://x.y/)"),
        ("<h2># a #</h2>", r"## # a \#"),
        ("<p><strong>굵게</strong>는 *</p>", r"**굵게**는 *"),
        ("<p><strong>a*</strong></p>", r"**a\***"),
        ("<p>b<strong>(가)</strong>c</p>", "b<strong>(가)</strong>c"),
        ("<p>b<em>(가)</em><em>나</em></p>", "b<em>(가)나</em>"),
        ("<p><a href=\"https://x.y/a\">https://x.y/a</a>를</p>", "<https://x.y/a>를"),
        ("<p>(<a href=\"https://x.y/a\">https://x.y/a</a>)</p>", "(https://x.y/a)"),
        ("<p><a href=\"https://x.y/\">a]b [1]</a></p>", r"[a\]b \[1\]](https://x.y/)"),
        ("<p><a href=\"https://x.y/\">a [1]</a></p>", "[a [1]](https://x.y/)"),
        (
            "<table><tbody><tr><th>a|b</th></tr><tr><td><code>c|d</code></td></tr></tbody></table>",
            "| a\\|b |\n| --- |\n| `c\\|d` |",
        ),
    ] {
        assert_eq!(again(storage).0, markdown, "{storage}");
    }
    for (alt, markdown) in [
        ("a]b", r"![a\]b](attachment:b.svg)"),
        ("a\\", r"![a\\](attachment:b.svg)"),
        ("a](b", r"![a\](b](attachment:b.svg)"),
        ("[a", r"![\[a](attachment:b.svg)"),
        ("a [1]", "![a [1]](attachment:b.svg)"),
        ("a|300", "<img src=\"attachment:b.svg\" alt=\"a|300\">"),
    ] {
        let storage = format!("<p><ac:image ac:alt=\"{alt}\"><ri:attachment ri:filename=\"b.svg\" /></ac:image></p>");
        assert_eq!(again(&storage), (markdown.to_owned(), storage));
    }
}

const FRAGMENTS: &[&str] = &[
    "a",
    "가",
    "é",
    "“",
    "😀",
    "\u{301}",
    "\u{3000}",
    "1",
    " ",
    " ",
    " ",
    ".",
    ",",
    "*",
    "**",
    "***",
    "_",
    "__",
    "~",
    "~~",
    "~~~",
    "`",
    "``",
    "```",
    "[",
    "]",
    "(",
    ")",
    "](",
    "[a]",
    "(b)",
    "!",
    "![",
    "&lt;",
    "&gt;",
    "&lt;b&gt;",
    "&lt;/b&gt;",
    "&lt;br&gt;",
    "&lt;!--",
    "--&gt;",
    "&lt;a",
    "&amp;",
    "&amp;amp;",
    "&amp;#35;",
    "amp;",
    ";",
    "\\",
    "\\\\",
    "|",
    "#",
    "# ",
    "- ",
    "-",
    "---",
    "+ ",
    "1. ",
    "1)",
    "=",
    "===",
    ":",
    "://",
    "//",
    "https",
    "https://x.y",
    "www.x.y",
    "a@x.y",
    "&gt; ",
    "[x] ",
    "[ ] ",
    "[^1]",
    "[!info]",
    "[a]: https://x.y/",
    "{#b}",
    "\"",
    "'",
    "<br />",
    "<br />",
    "<strong>a</strong>",
    "<strong>*</strong>",
    "<strong>(</strong>",
    "<strong>a <em>b</em></strong>",
    "<em>b</em>",
    "<em>_</em>",
    "<em><strong>c</strong>b</em>",
    "<del>c</del>",
    "<del>~</del>",
    "<u>*</u>",
    "<sup>2</sup>",
    "<code>a</code>",
    "<code>`</code>",
    "<code>\\|</code>",
    "<code>|</code>",
    "<a href=\"https://x.y/\">l</a>",
    "<a href=\"https://x.y/\">]</a>",
    "<a href=\"https://x.y/\">https://x.y/</a>",
    "<a href=\"https://x.y/\"><strong>[</strong></a>",
    "<ac:image ac:alt=\"i\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image>",
];

/// The same for a `PARTS`th of the texts that `FRAGMENTS` make in a row.
fn no_text_of_a_page_becomes_markdown(part: usize) {
    let places: Vec<_> = PLACES.iter().chain(ATTRIBUTES).collect();
    let mut state = part as u64;
    let mut next = |count: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % count
    };
    let mut wrong = String::new();
    for _ in 0..TRIES {
        let place = places[next(places.len())];
        let is_plain = ["ac:alt", "ri:filename", "\"title\"", "<code>"].iter().any(|sign| place.contains(sign));
        let mut text: String = (0..1 + next(7))
            .map(|_| FRAGMENTS[next(FRAGMENTS.len())])
            .filter(|fragment| !is_plain || !fragment.starts_with('<'))
            .collect();
        if is_plain {
            text = text.split_whitespace().collect::<Vec<_>>().join(" ").replace('"', "&quot;");
        }
        let storage = place.replace("{}", &text);
        // A link in a link is none, and a block without text is dropped.
        let is_empty = shown(&text).iter().all(|part| part == "<br>");
        let is_link = |storage: &str| ["<a ", "<ac:link"].iter().any(|tag| storage.contains(tag));
        if is_empty || is_link(place) && is_link(&text) {
            continue;
        }
        let (markdown, got) = again(&storage);
        if shown(&got.replace("%20", " ")) != shown(&storage) {
            wrong += &format!("\n  want {storage}\n  got  {got}\n  from {markdown:?}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Of each part.
const TRIES: usize = 2_000;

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
/// `[macro a]` is one of `PIECES`.
const MACROS: &[&str] = &["a", "anchor", "code", "expand", "info", "note", "panel", "tip", "warning"];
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

/// A page must not make a write attach a file of the user's computer.
#[test]
fn no_page_names_a_local_file() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let end = "x&#10;&#13;&#10;![y](../a.svg)";
    let bodies = [
        format!("<ac:link><ri:attachment ri:filename=\"{end}\" /><ac:link-body>a</ac:link-body></ac:link>"),
        format!("<ac:link ac:anchor=\"{end}\"><ac:link-body>a</ac:link-body></ac:link>"),
        format!("<ac:link ac:anchor=\"{end}\"><ri:page ri:content-title=\"B\" /></ac:link>"),
        format!("<ac:link><ri:content-entity ri:content-id=\"{end}\" /></ac:link>"),
        format!("<a href=\"https://x.y/{end}\">a</a>"),
        format!("<img src=\"https://x.y/{end}\" alt=\"300\" title=\"{end}\" />"),
        format!("<ac:image ac:alt=\"{end}\" ac:title=\"{end}\"><ri:url ri:value=\"https://x.y/{end}\" /></ac:image>"),
        format!("<ac:image><ri:attachment ri:filename=\"{end}\" /></ac:image>"),
        format!("<ac:structured-macro ac:name=\"{end}\" />"),
        format!(
            "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">{end}</ac:parameter></ac:structured-macro><ac:link ac:anchor=\"{end}\" />"
        ),
        format!(
            "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">{end}</ac:parameter><ac:plain-text-body>a</ac:plain-text-body></ac:structured-macro>"
        ),
        // A backtick there makes the line text, and then the code too.
        "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">a`</ac:parameter><ac:plain-text-body>![y](../a.svg)</ac:plain-text-body></ac:structured-macro>".to_owned(),
        "<img src=\"../a.svg\" /><ac:image><ri:url ri:value=\"../a.svg\" /></ac:image>![y](../a.svg)".to_owned(),
    ];
    for body in bodies {
        let markdown = storage_to_markdown(
            &format!("<p>{body}</p>"),
            &base,
            "DEV",
            &|_| None,
            &Macros::new(),
            &|_| None,
            &UNSTYLED,
        )
        .expect("Markdown");
        let got = markdown_to_storage(
            &markdown.text,
            &|path| panic!("{body} gives {:?}, which has {path}", markdown.text),
            &|_| None,
            &Macros::new(),
            &UNSTYLED,
        );
        assert!(got.expect("storage format").images.is_empty());
        assert!(!markdown.lost.to_string().contains(char::is_control), "{body} gives {:?}", markdown.lost);
    }
}

/// Whatever the text, the body is well-formed, only what the converter knows becomes an element or a macro, a text that
/// is not in the body is not lost in silence, and the images are those of the body.
fn check(markdown: &str) {
    let got = markdown_to_storage(markdown, &|_| Some("<svg/>".into()), &|_| None, &Macros::new(), &UNSTYLED)
        .expect("storage format");
    let Body { text: body, lost, images, .. } = got;
    let base = Url::parse("https://wiki.example.com").expect("URL");
    assert!(
        storage_to_markdown(&body, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &UNSTYLED).is_ok(),
        "{markdown:?} gives {body}"
    );
    let images: Vec<_> =
        images.into_iter().map(|image| (image.name, String::from_utf8(image.content).expect("SVG"))).collect();
    let shown = images.iter().map(|(_, svg)| svg.matches("끝").count()).sum::<usize>() + body.matches("끝").count();
    assert!(!lost.is_empty() || shown >= markdown.matches("끝").count(), "{markdown:?} gives {body}");
    assert!(!body.contains("svg:"), "{markdown:?} gives {body}");
    for (name, svg) in &images {
        assert!(body.contains(&format!("ri:filename=\"{name}\"")), "{markdown:?} does not show {name}");
        assert!(is_well_formed(svg), "{markdown:?} gives {svg}");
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
            let name = attributes.strip_prefix("ac:name=\"").and_then(|name| name.strip_suffix(['"', '/']));
            let name = name.map(|name| name.trim_end_matches("\" "));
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
    ($check:ident $($name:ident $part:literal)*) => {
        $(#[test]
        fn $name() {
            $check($part);
        })*
    };
}

parts! {
    no_text_of_a_page_becomes_markdown
    no_text_of_a_page_becomes_markdown_0 0
    no_text_of_a_page_becomes_markdown_1 1
    no_text_of_a_page_becomes_markdown_2 2
    no_text_of_a_page_becomes_markdown_3 3
    no_text_of_a_page_becomes_markdown_4 4
    no_text_of_a_page_becomes_markdown_5 5
    no_text_of_a_page_becomes_markdown_6 6
    no_text_of_a_page_becomes_markdown_7 7
    no_text_of_a_page_becomes_markdown_8 8
    no_text_of_a_page_becomes_markdown_9 9
    no_text_of_a_page_becomes_markdown_10 10
    no_text_of_a_page_becomes_markdown_11 11
    no_text_of_a_page_becomes_markdown_12 12
    no_text_of_a_page_becomes_markdown_13 13
    no_text_of_a_page_becomes_markdown_14 14
    no_text_of_a_page_becomes_markdown_15 15
}

parts! {
    no_text_becomes_markup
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
        // Each fence hides the drawings behind it until its own is out of the text.
        ("fences in drawings", "<svg><style><![CDATA[\n\n```a\n\n]]></style></svg>\n\n".repeat(2_000)),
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
                let time = time(|| {
                    assert!(
                        markdown_to_storage(text, &|_| Some(file.clone().into()), &|_| None, &Macros::new(), &UNSTYLED)
                            .is_ok(),
                        "{name}"
                    )
                });
                assert!(time < Duration::from_secs(10), "{name} takes {time:?}");
            });
        }
    });
}

#[test]
fn a_long_page_is_read_in_no_longer_than_its_length() {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let parts = [
        "a",
        "*",
        "* ",
        "*a ",
        "a* ",
        "_",
        "~",
        "~a",
        "~~a",
        "`",
        "`a``",
        "``a`",
        "[",
        "]",
        "](",
        "](a",
        "](a \"",
        "[a](",
        "![",
        "[^1",
        "(",
        ")",
        "&lt;",
        "&lt;a",
        "&lt;a ",
        "&lt;aa:",
        "&lt;!--",
        "&lt;aa://",
        "&gt;",
        "&amp;",
        "&amp;a",
        "&amp;#1",
        "\\",
        "\\|",
        "|",
        "-",
        "- ",
        "=",
        ":",
        "://",
        "http://",
        "www.",
        "www.a",
        "@",
        "a@a.",
        "a@",
        ".",
        "{#a",
        "1",
        "가",
        "<br />",
        "<br /><br />",
        "<u>*</u>",
        "[~a](#b",
        "<ac:link><ri:user ri:username=\"a\" /></ac:link>(#b)",
        "<strong>*</strong>",
        "<strong>a</strong> ",
        "<em>a</em>",
        "<del>~</del>~",
        "<del>a</del>",
        "<code>`</code>",
        "<code>a</code>*",
        "<a href=\"https://x.y/\">[</a>",
        "<a href=\"https://x.y/\">https://x.y/</a>",
        "<a href=\"#a\">a</a>",
        "</p><p>",
        "</p><h2>a</h2><p>",
        "<ac:image ac:alt=\"]\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image>",
        "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">a</ac:parameter></ac:structured-macro>",
    ];
    std::thread::scope(|scope| {
        for part in parts {
            let base = &base;
            scope.spawn(move || {
                let storage = format!("<p>{}&gt;)</p>", part.repeat(200_000 / part.len()));
                let time = time(|| {
                    assert!(
                        storage_to_markdown(&storage, base, "DEV", &|_| None, &Macros::new(), &|_| None, &UNSTYLED)
                            .is_ok(),
                        "{part}"
                    )
                });
                assert!(time < Duration::from_secs(5), "{part} takes {time:?}");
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
    let time = time(|| {
        let got =
            markdown_to_storage("![b](a.svg)", &|_| Some(file.clone().into()), &|_| None, &Macros::new(), &UNSTYLED)
                .expect("storage format");
        assert_eq!(got.images.len(), 1);
    });
    assert!(time < Duration::from_secs(10), "{time:?}");
}

#[test]
fn deep_nesting_is_an_error() {
    let error = |markdown: String| {
        markdown_to_storage(&markdown, &|_| None, &|_| None, &Macros::new(), &UNSTYLED).err().unwrap_or_default()
    };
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
