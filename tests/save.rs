//! Runs `read … show --save` against servers of the test's own.

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::thread;

use serde_json::{Value, json};

use common::{Out, Reply, Server, call, done, failed, home, lab, ok, run, status};

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\"/>";
const PAGE: &str = "GET /rest/api/content/123?expand=body.storage%2Cversion%2Cspace%2Cancestors";

fn image(name: &str) -> String {
    format!("<p><ac:image ac:alt=\"그림\"><ri:attachment ri:filename=\"{name}\" /></ac:image></p>")
}

/// A server with one page, whose attachments all have `SVG`, but for a few names. Confluence answers a request for an
/// attachment that is not there with its login page.
fn page(body: &str) -> Server {
    let page = json!({
        "id": "123", "type": "page", "title": "Notes", "space": {"key": "DEV", "name": "Development"},
        "version": {"number": 7, "when": "2026-12-25", "by": {"username": "kim", "displayName": "Kim"}},
        "body": {"storage": {"value": body}}
    });
    Server::start(move |path, _| match path {
        _ if path.starts_with("/rest/api/content/123?") => ok(page.clone()),
        _ if path.starts_with("/rest/api/user/current") => ok(json!({"type": "known", "username": "kim"})),
        "/rest/api/content/123/child/attachment?filename=gone.svg" => ok(json!({"results": []})),
        _ if path.starts_with("/rest/api/content/123/child/attachment?") => ok(json!({"results": [{}]})),
        "/download/attachments/123/gone.svg" => status(302, Value::Null).header("Location", "/login.action"),
        "/download/attachments/123/broken.svg" => status(500, Value::Null),
        "/download/attachments/123/login.svg" => Reply { body: "<html>Log in</html>".to_owned(), ..ok(Value::Null) },
        _ if path.starts_with("/download/attachments/123/") => Reply { body: SVG.to_owned(), ..ok(Value::Null) },
        _ => status(404, Value::Null),
    })
}

/// The directory that atldc runs in, without the files of an earlier run.
fn clean(name: &str) -> PathBuf {
    let home = home(name);
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).expect("home");
    home
}

/// What is in `folder` but the config.
fn files(folder: &Path) -> Vec<String> {
    let names =
        fs::read_dir(folder).expect("folder").map(|e| e.expect("entry").file_name().into_string().expect("name"));
    let mut names: Vec<_> = names.filter(|name| name != "atldc").collect();
    names.sort();
    names
}

fn save(name: &str, server: &Server, file: &str) -> Out {
    run(name, &lab(server), &["read", "page", "show", "123", "--save", file])
}

#[test]
fn a_page_is_saved_with_its_svg_images() {
    let home = clean("page");
    let body = [image("구조 도.svg"), image("a.png"), image("구조 도.svg"), "<h1>End</h1><hr />".to_owned()].concat();
    let server = page(&format!("{body}<ac:structured-macro ac:name=\"toc\" />"));
    let out = save("page", &server, "docs/new/notes.md");
    done(&out);
    let expected = format!(
        "Notes
{}/pages/viewpage.action?pageId=123 (server lab)

Id: 123
Space: DEV (Development)
Version: 7, 2026-12-25, Kim (kim)

Body (Markdown; simplified: macro toc; --json has the original, but no write takes it): saved to docs/new/notes.md
Images: docs/new/구조 도.svg
Images not saved, as only SVG files can be: a.png
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let markdown = "![그림](<구조 도.svg>)\n\n![그림](attachment:a.png)\n\n![그림](<구조 도.svg>)\n\n# End\n\n---\n\n[macro toc]\n";
    assert_eq!(fs::read_to_string(home.join("docs/new/notes.md")).expect("Markdown"), markdown);
    assert_eq!(fs::read_to_string(home.join("docs/new/구조 도.svg")).expect("image"), SVG);
    assert_eq!(
        server.lines(),
        [
            PAGE,
            "GET /rest/api/content/123/child/attachment?filename=%EA%B5%AC%EC%A1%B0+%EB%8F%84.svg",
            "GET /download/attachments/123/%EA%B5%AC%EC%A1%B0%20%EB%8F%84.svg"
        ],
        "each image is fetched once"
    );

    let args = ["preview", "page", "create", "--space", "DEV", "--title", "N", "--body-file", "docs/new/notes.md"];
    let sent = run("page", &lab(&server), &args);
    done(&sent);
    assert!(sent.stdout.contains("\nAttachments: 구조-도-"), "{}", sent.stdout);
}

#[test]
fn a_file_that_exists_is_kept() {
    let home = clean("kept");
    fs::write(home.join("notes.md"), "mine").expect("file");
    let server = page("<p>a</p>");
    failed(&save("kept", &server, "notes.md"), 2, &["notes.md exists"]);
    assert_eq!(server.lines(), [""; 0]);
    assert_eq!(fs::read_to_string(home.join("notes.md")).expect("file"), "mine");

    // The images before it in the order of the names are not left behind.
    fs::write(home.join("b.svg"), "mine").expect("file");
    let server = page(&[image("a.svg"), image("b.svg")].concat());
    failed(&save("kept", &server, "new.md"), 2, &["b.svg exists"]);
    assert_eq!(fs::read_to_string(home.join("b.svg")).expect("file"), "mine");
    assert_eq!(files(&home), ["b.svg", "notes.md"]);

    // An image that another page has saved is no reason to refuse.
    fs::write(home.join("b.svg"), SVG).expect("file");
    done(&save("kept", &server, "new.md"));
    assert_eq!(files(&home), ["a.svg", "b.svg", "new.md", "notes.md"]);
}

#[test]
fn a_link_to_nothing_is_not_followed() {
    let home = clean("links");
    symlink("target.md", home.join("notes.md")).expect("link");
    symlink("target.svg", home.join("b.svg")).expect("link");
    let server = page(&[image("a.svg"), image("b.svg")].concat());
    failed(&save("links", &server, "notes.md"), 2, &["notes.md exists"]);
    assert_eq!(server.lines(), [""; 0]);
    failed(&save("links", &server, "new.md"), 2, &["b.svg exists"]);
    assert_eq!(files(&home), ["b.svg", "notes.md"]);
}

#[test]
fn pages_with_the_same_images_can_be_saved_at_once() {
    let home = clean("at-once");
    let names: Vec<_> = (0..30).map(|i| format!("{i}.svg")).collect();
    let body = names.iter().map(|name| image(name)).collect::<String>();
    let server = page(&body);
    done(&save("at-once", &server, "first.md"));
    for round in 0..10 {
        names.iter().for_each(|name| fs::remove_file(home.join(name)).expect("image"));
        thread::scope(|scope| {
            for i in 0..4 {
                let file = format!("{round}-{i}.md");
                scope.spawn(move || done(&call("at-once", &["read", "page", "show", "123", "--save", &file], "")));
            }
        });
    }
    assert_eq!(files(&home).len(), 30 + 1 + 40);
}

/// Users allow `atldc read` for good, so it must not make a file that some program runs.
#[test]
fn only_markdown_files_are_made() {
    let home = clean("kinds");
    let server = page("<p>a</p>");
    for file in ["run.sh", "docs", ".bashrc", ".md", "docs/", "a.md/", "-"] {
        failed(&save("kinds", &server, file), 2, &["name of a Markdown file"]);
        assert!(!home.join(file).exists(), "{file}");
    }
    assert_eq!(server.lines(), [""; 0]);
}

#[test]
fn the_server_does_not_choose_where_an_image_goes() {
    let home = clean("names");
    let long = format!("{}.svg", "가".repeat(90));
    let names =
        [&long, "../up.svg", "/tmp/up.svg", ".hidden.svg", "a\\b.svg", "c:up.svg", "a&#10;b.svg", "a|b.svg", "up.html"];
    let server = page(&names.map(image).concat());
    let out = save("names", &server, "docs/notes.md");
    done(&out);
    assert!(out.stdout.contains("\nImages not saved, as only SVG files can be: ../up.svg, "), "{}", out.stdout);
    assert_eq!(server.lines(), [PAGE]);
    assert_eq!(out.stdout.lines().count(), 9, "a name makes no line: {}", out.stdout);
    assert_eq!(files(&home.join("docs")), ["notes.md"]);
    assert_eq!(files(&home), ["docs"]);
}

/// Confluence takes a `+` for a space, and refuses a `[`.
#[test]
fn the_name_of_an_image_is_encoded_in_its_url() {
    let home = clean("encoded");
    let server = page(&image("a+b [1];%.svg"));
    done(&save("encoded", &server, "notes.md"));
    let line = "GET /download/attachments/123/a%2Bb%20%5B1%5D%3B%25.svg";
    assert!(server.lines().iter().any(|asked| asked == line), "{:?}", server.lines());
    assert_eq!(files(&home), ["a+b [1];%.svg", "notes.md"]);
}

#[test]
fn what_the_server_does_not_have_as_svg_stays_an_attachment() {
    let home = clean("gone");
    let server = page(&[image("gone.svg"), image("a.svg"), image("login.svg")].concat());
    let out = save("gone", &server, "notes.md");
    done(&out);
    assert!(
        out.stdout.ends_with("\nImages: a.svg\nImages not saved, as only SVG files can be: gone.svg, login.svg\n"),
        "{}",
        out.stdout
    );
    let markdown = fs::read_to_string(home.join("notes.md")).expect("Markdown");
    assert_eq!(markdown, "![그림](attachment:gone.svg)\n\n![그림](a.svg)\n\n![그림](attachment:login.svg)\n");
}

#[test]
fn nothing_is_saved_when_an_image_or_the_body_fails() {
    let home = clean("fails");
    let server = page(&[image("a.svg"), image("broken.svg"), image("c.svg")].concat());
    failed(&save("fails", &server, "notes.md"), 1, &["500", "broken.svg"]);
    assert_eq!(server.lines().len(), 5, "nothing is fetched after the failure: {:?}", server.lines());
    failed(&save("fails", &page("<p>a & b"), "notes.md"), 1, &["cannot convert", "--json"]);
    // The name is too long for the file system.
    failed(&save("fails", &page(&image("a.svg")), &format!("{}.md", "a".repeat(300))), 1, &["cannot write"]);
    assert_eq!(files(&home), [""; 0]);
}

#[test]
fn a_saved_page_is_neither_json_nor_a_part() {
    clean("options");
    let server = page("<p>a</p>");
    for more in [&["--json"][..], &["--part", "all"]] {
        let args = [&["read", "page", "show", "123", "--save", "a.md"], more].concat();
        failed(&run("options", &lab(&server), &args), 2, &["cannot be used with"]);
    }
    assert_eq!(server.lines(), [""; 0]);
}
