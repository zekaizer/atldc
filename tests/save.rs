//! Runs `read … show --save` against servers of the test's own.

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use dc_markup::{CodeBlock, with_source};
use serde_json::{Value, json};

use common::{Out, Reply, Server, call, configure, done, failed, home, lab, lab_with_macros, ok, run, status};

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\"/>";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\xff\r\n";
const PAGE: &str = "GET /rest/api/content/123?expand=body.storage%2Cversion%2Cspace%2Cancestors%2Cmetadata.labels%2Cchildren.attachment";

fn image(name: &str) -> String {
    format!("<p><ac:image ac:alt=\"그림\"><ri:attachment ri:filename=\"{name}\" /></ac:image></p>")
}

/// A server with one page, whose attachments all have `SVG`, but for a few names. Confluence answers a request for an
/// attachment that is not there with its login page, and compresses a JPEG again without `download=true`.
fn page(body: &str) -> Server {
    page_with(body, |_| None)
}

/// As `page`. `special` can answer in its place: it gets the path with its query.
fn page_with(body: &str, special: impl Fn(&str) -> Option<Reply> + Send + 'static) -> Server {
    let page = json!({
        "id": "123", "type": "page", "title": "Notes", "space": {"key": "DEV", "name": "Development"},
        "version": {"number": 7, "when": "2026-12-25", "by": {"username": "kim", "displayName": "Kim"}},
        "body": {"storage": {"value": body}}
    });
    let usual = move |path: &str| match path {
        _ if path.starts_with("/rest/api/content/123?") => ok(page.clone()),
        _ if path.starts_with("/rest/api/user/current") => ok(json!({"type": "known", "username": "kim"})),
        "/rest/api/content/123/child/attachment?filename=gone.svg" => ok(json!({"results": []})),
        _ if path.starts_with("/rest/api/content/123/child/attachment?") => ok(json!({"results": [{}]})),
        "/download/attachments/123/gone.svg?download=true" => {
            status(302, Value::Null).header("Location", "/login.action")
        }
        "/download/attachments/123/broken.svg?download=true" => status(500, Value::Null),
        "/download/attachments/123/a.png?download=true" => Reply { body: PNG.into(), ..ok(Value::Null) },
        "/download/attachments/123/login.svg?download=true" | "/download/attachments/123/login.png?download=true" => {
            Reply { body: format!("<!DOCTYPE html><html><body>{SVG}Log in</body></html>").into(), ..ok(Value::Null) }
        }
        "/download/attachments/123/html.svg?download=true" => {
            let text = "<foreignObject><html xmlns=\"http://www.w3.org/1999/xhtml\"/></foreignObject>";
            Reply { body: format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{text}</svg>").into(), ..ok(Value::Null) }
        }
        _ if path.starts_with("/download/attachments/123/") => Reply { body: SVG.into(), ..ok(Value::Null) },
        _ => status(404, Value::Null),
    };
    Server::start(move |path, _| special(path).unwrap_or_else(|| usual(path)))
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
fn a_saved_page_names_the_users_that_it_mentions() {
    let home = clean("mentions");
    let link = |key: &str| format!("<ac:link><ri:user ri:userkey=\"{key}\" /></ac:link>");
    let server = page_with(&format!("<p>{} {}</p>{}", link("k2"), link("k9"), image("a.png")), |path| match path {
        "/rest/api/user?key=k2" => Some(ok(json!({"type": "known", "username": "lee", "displayName": "Lee"}))),
        _ => None,
    });
    let out = save("mentions", &server, "notes.md");
    done(&out);
    assert!(out.stdout.contains("\nMentioned: Lee (lee)\n\nBody (Markdown): saved to notes.md\n"), "{}", out.stdout);
    let saved = fs::read_to_string(home.join("notes.md")).expect("Markdown");
    assert_eq!(saved, "[~lee] [~userkey:k9]\n\n![그림](a.png)\n");
    let asked = server.lines().into_iter().filter(|line| line.contains("/rest/api/user?")).count();
    assert_eq!(asked, 2);
}

#[test]
fn a_page_is_saved_with_its_images() {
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
Body hash: 4fddec4c6f3716b5

Body (Markdown; simplified: macro toc; --json has the original, but no write takes it): saved to docs/new/notes.md
Images: docs/new/a.png, docs/new/구조 도.svg
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let markdown =
        "![그림](<구조 도.svg>)\n\n![그림](a.png)\n\n![그림](<구조 도.svg>)\n\n# End\n\n---\n\n[macro toc]\n";
    assert_eq!(fs::read_to_string(home.join("docs/new/notes.md")).expect("Markdown"), markdown);
    assert_eq!(fs::read_to_string(home.join("docs/new/구조 도.svg")).expect("image"), SVG);
    assert_eq!(fs::read(home.join("docs/new/a.png")).expect("image"), PNG);
    assert_eq!(
        server.lines(),
        [
            PAGE,
            "GET /rest/api/content/123/child/attachment?filename=a.png",
            "GET /download/attachments/123/a.png?download=true",
            "GET /rest/api/content/123/child/attachment?filename=%EA%B5%AC%EC%A1%B0+%EB%8F%84.svg",
            "GET /download/attachments/123/%EA%B5%AC%EC%A1%B0%20%EB%8F%84.svg?download=true"
        ],
        "each image is fetched once"
    );

    let args = ["preview", "page", "create", "--space", "DEV", "--title", "N", "--body-file", "docs/new/notes.md"];
    let sent = run("page", &lab(&server), &args);
    done(&sent);
    assert!(sent.stdout.contains("\nAttachments: 구조-도-"), "{}", sent.stdout);
}

#[test]
fn an_old_version_is_saved_with_the_images_of_the_page() {
    let server = page_with(&image("new.svg"), |path| {
        let old = json!({
            "id": "123", "type": "page", "status": "historical", "title": "Notes", "body": {"storage": {"value": image("a.svg")}},
            "version": {"number": 3, "when": "2026-12-20", "by": {"username": "lee", "displayName": "Lee"}}
        });
        path.contains("status=historical&version=3").then(|| ok(old.clone()))
    });
    let folder = clean("old-version");
    let args = ["read", "page", "show", "123", "--version", "3", "--save", "old.md"];
    let out = run("old-version", &lab(&server), &args);
    done(&out);
    assert!(out.stdout.contains("\nVersion: 3, 2026-12-20, Lee (lee)\nNot the present version"), "{}", out.stdout);
    assert!(!out.stdout.contains("Body hash"), "{}", out.stdout);
    assert_eq!(files(&folder), ["a.svg", "old.md"]);
    assert_eq!(fs::read_to_string(folder.join("old.md")).expect("file"), "![그림](a.svg)\n");
}

#[test]
fn a_diagram_is_saved_as_its_code_block() {
    let block = CodeBlock { info: "mermaid".to_owned(), text: "flowchart LR\n  가 --> 나\n".to_owned() };
    let drawn = with_source(SVG, &block).expect("SVG");
    let home = clean("diagram");
    let in_text = format!("<p>in {}", &image("b.svg")[3..]);
    let body = [image("a.svg"), image("b.svg"), in_text, image("c.svg")].concat();
    let server = page_with(&body, move |path| {
        let content = if path.contains("c.svg") { SVG } else { &drawn };
        path.starts_with("/download/").then(|| Reply { body: content.into(), ..ok(Value::Null) })
    });
    let out = save("diagram", &server, "notes.md");
    done(&out);
    let names = "Images: b.svg, c.svg\nImages saved as the code blocks that they are drawn from: a.svg, b.svg\n";
    assert!(out.stdout.ends_with(&format!("): saved to notes.md\n{names}")), "{}", out.stdout);
    let fence = "```mermaid\nflowchart LR\n  가 --> 나\n```";
    assert_eq!(
        fs::read_to_string(home.join("notes.md")).expect("Markdown"),
        format!("{fence}\n\n{fence}\n\nin ![그림](b.svg)\n\n![그림](c.svg)\n")
    );
    assert_eq!(files(&home), ["b.svg", "c.svg", "notes.md"]);
}

#[test]
fn a_macro_that_the_config_names_is_saved_as_its_code_block() {
    let home = clean("macro");
    let code = "<ac:plain-text-body><![CDATA[앱 -> 서버 : a <b>\n\n  ]]]]><![CDATA[>]]></ac:plain-text-body>";
    let body = format!("<ac:structured-macro ac:name=\"plantuml\">{code}</ac:structured-macro>");
    let server = page(&body);
    let config = lab_with_macros(&server);
    let out = run("macro", &config, &["read", "page", "show", "123", "--save", "notes.md"]);
    done(&out);
    assert!(out.stdout.ends_with("\nBody (Markdown): saved to notes.md\n"), "{}", out.stdout);
    let markdown = fs::read_to_string(home.join("notes.md")).expect("Markdown");
    assert_eq!(markdown, "```puml\n앱 -> 서버 : a <b>\n\n  ]]>\n```\n");
    assert_eq!(server.lines(), [PAGE]);

    let args = ["preview", "page", "create", "--space", "DEV", "--title", "N", "--body-file", "notes.md"];
    let sent = run("macro", &config, &args);
    done(&sent);
    assert!(sent.stdout.ends_with(&format!("\nBody (Confluence storage format):\n{body}\n")), "{}", sent.stdout);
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

/// An atldc that was killed left them, or one runs in another container, where the ids of the processes are the same.
#[test]
fn a_file_of_an_atldc_with_the_same_process_id_is_no_obstacle() {
    let home = clean("same-id");
    let server = page(&image("a.svg"));
    configure("same-id", &lab(&server));
    let out = Command::new("sh")
        .args(["-c", "touch .atldc-$$ .atldc-$$-0; exec \"$0\" \"$@\"", env!("CARGO_BIN_EXE_atldc")])
        .args(["read", "page", "show", "123", "--save", "notes.md"])
        .env("XDG_CONFIG_HOME", &home)
        .current_dir(&home)
        .output()
        .expect("run");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let files = files(&home);
    assert_eq!((files.len(), &files[2..]), (4, &["a.svg".to_owned(), "notes.md".to_owned()][..]), "{files:?}");
}

/// Users allow `atldc read` for good, so it must not make a file that some program runs.
#[test]
fn only_markdown_files_are_made() {
    let home = clean("kinds");
    let server = page("<p>a</p>");
    for file in ["run.sh", "docs", ".bashrc", ".md", "docs/", "a.md/", "-"] {
        failed(&save("kinds", &server, file), 2, &["name of a Markdown file"]);
        let issue = run("kinds", &lab(&server), &["read", "issue", "show", "PROJ-1", "--save", file]);
        failed(&issue, 2, &["name of a Markdown file"]);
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
    assert!(
        out.stdout.contains(
            "\nImages not saved, as only attached SVG, PNG, JPEG, GIF, WebP and BMP files up to 64 MB with a valid file name can be: ../up.svg, "
        ),
        "{}",
        out.stdout
    );
    assert_eq!(server.lines(), [PAGE]);
    assert_eq!(out.stdout.lines().count(), 10, "a name makes no line: {}", out.stdout);
    assert_eq!(files(&home.join("docs")), ["notes.md"]);
    assert_eq!(files(&home), ["docs"]);
}

/// Confluence takes a `+` for a space, and refuses a `[`.
#[test]
fn the_name_of_an_image_is_encoded_in_its_url() {
    let home = clean("encoded");
    let server = page(&image("a+b [1];%.svg"));
    done(&save("encoded", &server, "notes.md"));
    let line = "GET /download/attachments/123/a%2Bb%20%5B1%5D%3B%25.svg?download=true";
    assert!(server.lines().iter().any(|asked| asked == line), "{:?}", server.lines());
    assert_eq!(files(&home), ["a+b [1];%.svg", "notes.md"]);
}

#[test]
fn what_the_server_does_not_have_as_an_image_stays_an_attachment() {
    let home = clean("gone");
    let server = page(
        &[
            image("gone.svg"),
            image("a.svg"),
            image("login.svg"),
            image("html.svg"),
            image("login.png"),
            image("a.tiff"),
        ]
        .concat(),
    );
    let out = save("gone", &server, "notes.md");
    done(&out);
    assert!(
        out.stdout.ends_with(
            "\nImages: a.svg, html.svg\nImages not saved, as only attached SVG, PNG, JPEG, GIF, WebP and BMP files up to 64 MB with a valid file name can be: a.tiff, gone.svg, login.png, login.svg\n"
        ),
        "{}",
        out.stdout
    );
    let markdown = fs::read_to_string(home.join("notes.md")).expect("Markdown");
    assert_eq!(
        markdown,
        "![그림](attachment:gone.svg)\n\n![그림](a.svg)\n\n![그림](attachment:login.svg)\n\n![그림](html.svg)\n\n![그림](attachment:login.png)\n\n![그림](attachment:a.tiff)\n"
    );
}

/// `--body-file` would refuse these, so they are no images for `--save` either.
#[test]
fn what_no_write_takes_is_not_saved() {
    let contents = [
        ("login.png", "<!DOCTYPE HTML><HTML><BODY><svg width=\"9\"/>Log in</BODY></HTML>"),
        ("note.png", "#!/bin/sh\n# <svg\necho a"),
        ("broken.svg", "<svg><g></svg>"),
        ("empty.gif", ""),
    ];
    let home = clean("refused");
    let bodies = contents.map(|(name, content)| (format!("/{name}?download=true"), content));
    let other = page_with(&contents.map(|(name, _)| image(name)).concat(), move |path| {
        let (_, content) = bodies.iter().find(|(end, _)| path.ends_with(end))?;
        Some(Reply { body: (*content).into(), ..ok(Value::Null) })
    });
    let out = save("refused", &other, "notes.md");
    done(&out);
    assert!(out.stdout.ends_with(" can be: broken.svg, empty.gif, login.png, note.png\n"), "{}", out.stdout);
    assert_eq!(files(&home), ["notes.md"]);
}

#[test]
fn an_image_that_is_too_large_does_not_keep_the_text_from_being_saved() {
    let home = clean("large");
    let server = page_with(&[image("a.png"), image("large.png")].concat(), |path| {
        let large = || Reply { body: [PNG, &vec![0; 64 << 20][..]].concat(), ..ok(Value::Null) };
        path.starts_with("/download/attachments/123/large.png").then(large)
    });
    let out = save("large", &server, "notes.md");
    done(&out);
    assert!(out.stdout.contains("\nImages: a.png\n") && out.stdout.ends_with(" can be: large.png\n"), "{}", out.stdout);
    assert_eq!(files(&home), ["a.png", "notes.md"]);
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

/// Jira shows the last of the attachments with one name. The URL that it gives for one may have another host.
#[test]
fn the_description_of_an_issue_is_saved() {
    let home = clean("issue");
    let attachment = |id: &str, name: &str| json!({"id": id, "filename": name, "content": "http://other.invalid/x"});
    let issue = json!({
        "key": "PROJ-1",
        "names": {"status": "Status", "environment": "Environment", "description": "Description"},
        "fields": {
            "summary": "Build fails", "status": {"name": "Open"}, "environment": "Linux",
            "description": "h1. Log\n\n!a+b.svg|width=300! !b.png! !gone.svg! [^b.png] [^a-z] {color:red}*now*{color}",
            "attachment": [attachment("9", "a+b.svg"), attachment("10", "a+b.svg"), attachment("8", "a+b.svg"), attachment("7", "b.png")],
            "comment": {"total": 2, "comments": [{"id": "1", "body": "first"}, {"id": "2", "body": "second"}]}
        }
    });
    let server = Server::jira(move |path| match path {
        _ if path.starts_with("/rest/api/2/issue/PROJ-1?") => ok(issue.clone()),
        "/secure/attachment/10/a%2Bb.svg" => Reply { body: SVG.into(), ..ok(Value::Null) },
        "/secure/attachment/7/b.png" => Reply { body: PNG.into(), ..ok(Value::Null) },
        _ => status(302, Value::Null).header("Location", "/login.jsp"),
    });
    let out = run("issue", &lab(&server), &["read", "issue", "show", "PROJ-1", "--save", "docs/PROJ-1.md"]);
    done(&out);
    let expected = format!(
        "PROJ-1 Build fails
{}/browse/PROJ-1 (server lab)

Body hash: 53d752fa247b8378
Status: Open
Environment: not shown with --save
Comments: 2, not saved without --with-comments

Description (Markdown; simplified: colour; --json has the original, but no write takes it): saved to docs/PROJ-1.md
Images: docs/a+b.svg, docs/b.png
Images not saved, as only attached SVG, PNG, JPEG, GIF, WebP and BMP files up to 64 MB with a valid file name can be: gone.svg
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let markdown =
        "# Log\n\n![|300](a+b.svg) ![](b.png) ![](attachment:gone.svg) [b.png](attachment:b.png) [^a-z] **now**\n";
    assert_eq!(fs::read_to_string(home.join("docs/PROJ-1.md")).expect("Markdown"), markdown);
    assert_eq!(files(&home.join("docs")), ["PROJ-1.md", "a+b.svg", "b.png"]);
    assert_eq!(fs::read(home.join("docs/b.png")).expect("image"), PNG);
    assert_eq!(server.lines().len(), 4, "{:?}", server.lines());

    let args = ["preview", "issue", "create", "--project", "PROJ", "--type", "Task", "--title", "N"];
    let sent = run("issue", &lab(&server), &[&args[..], &["--body-file", "docs/PROJ-1.md"]].concat());
    done(&sent);
    assert!(sent.stdout.contains("|width=300!"), "{}", sent.stdout);
}

#[test]
fn a_comment_is_saved_with_its_images() {
    let home = clean("comment");
    let server = Server::start(|path, _| match path.split('?').next().expect("path") {
        "/rest/api/content/778" => ok(json!({
            "id": "778", "type": "comment", "container": {"id": "123"}, "space": {"key": "DEV"}, "version": {"number": 1},
            "body": {"storage": {"value": "<p>One</p><p><ac:image><ri:attachment ri:filename=\"b.png\" /></ac:image></p>"}}
        })),
        "/rest/api/content/123/child/attachment" => ok(json!({"results": [{"id": "att1"}]})),
        "/rest/api/2/issue/PROJ-1/comment/5" => ok(json!({"id": "5", "body": "Two\r\n\r\n!b.png!"})),
        "/rest/api/2/issue/PROJ-1" => {
            ok(json!({"key": "PROJ-1", "fields": {"attachment": [{"id": "7", "filename": "b.png"}]}}))
        }
        "/download/attachments/123/b.png" | "/secure/attachment/7/b.png" => {
            Reply { body: PNG.into(), ..ok(Value::Null) }
        }
        other => panic!("{other}"),
    });
    for (args, markdown) in [
        (["read", "page", "comment", "123", "778", "--save", "page/c.md"], "One\n\n![](b.png)\n"),
        (["read", "issue", "comment", "PROJ-1", "5", "--save", "issue/c.md"], "Two\n\n![](b.png)\n"),
    ] {
        let out = run("comment", &lab(&server), &args);
        done(&out);
        let folder = args[6].split('/').next().expect("folder");
        let saved = format!("\nBody (Markdown): saved to {}\nImages: {folder}/b.png\n", args[6]);
        assert!(out.stdout.ends_with(&saved), "{}", out.stdout);
        assert_eq!(fs::read_to_string(home.join(args[6])).expect("Markdown"), markdown);
        assert_eq!(fs::read(home.join(folder).join("b.png")).expect("image"), PNG);
    }
}

/// A page with one attachment, which has `bytes` bytes by the list, and whose content is `content`.
fn attached(name: &'static str, bytes: usize, content: impl Fn() -> Reply + Send + 'static) -> Server {
    Server::start(move |path, _| match path.split('?').next().expect("path") {
        "/rest/api/content/123/child/attachment" if path.contains("filename=no.txt") => ok(json!({"results": []})),
        "/rest/api/content/123/child/attachment" => ok(json!({"results": [{
            "id": "9", "title": name, "extensions": {"mediaType": "application/pdf", "fileSize": bytes},
            "version": {"number": 2, "when": "2026-12-25", "by": {"username": "kim", "displayName": "Kim"}}
        }]})),
        _ if path.starts_with("/download/attachments/123/") => content(),
        other => panic!("{other}"),
    })
}

fn save_attachment(name: &str, server: &Server, attachment: &str, file: &str) -> Out {
    run(name, &lab(server), &["read", "page", "attachment", "123", attachment, "--save", file])
}

#[test]
fn an_attachment_is_saved_as_it_is() {
    let home = clean("attachment");
    let content = b"%PDF\0\xff\r\n\x1b[2J";
    let server = attached("보고 a+b;1%.pdf", content.len(), || Reply { body: content.into(), ..ok(Value::Null) });
    // Confluence finds a name in any case.
    let out = save_attachment("attachment", &server, "보고 A+b;1%.pdf", "new/docs/report.PDF");
    done(&out);
    let expected = "Attachment 보고 a+b;1%.pdf on page 123 (server lab)

Type: application/pdf
Version: 2, 2026-12-25, Kim (kim)

File (12 bytes): saved to new/docs/report.PDF
";
    assert_eq!(out.stdout, expected);
    assert_eq!(fs::read(home.join("new/docs/report.PDF")).expect("file"), content);
    assert_eq!(files(&home.join("new/docs")), ["report.PDF"]);
    let name = "%EB%B3%B4%EA%B3%A0";
    assert_eq!(
        server.lines(),
        [
            format!("GET /rest/api/content/123/child/attachment?filename={name}+A%2Bb%3B1%25.pdf&expand=version"),
            format!("GET /download/attachments/123/{name}%20a%2Bb%3B1%25.pdf?download=true"),
        ]
    );
}

/// Only an answer that atldc has in its memory has a limit.
#[test]
fn an_attachment_can_be_larger_than_an_answer() {
    const SIZE: usize = (64 << 20) + 1;
    let home = clean("large-attachment");
    let server = attached("a.zip", SIZE, || Reply { body: vec![7; SIZE], ..ok(Value::Null) });
    done(&save_attachment("large-attachment", &server, "a.zip", "a.zip"));
    assert_eq!(fs::metadata(home.join("a.zip")).expect("file").len(), SIZE as u64);
}

/// Confluence answers a request for a file that is not there with 200 and a page.
#[test]
fn an_attachment_that_is_not_what_the_list_says_is_not_saved() {
    let home = clean("other-attachment");
    let reply = |body: &'static str| move || Reply { body: body.into(), ..ok(Value::Null) };
    let cut = || Reply { headers: vec![("Transfer-Encoding", "chunked".into())], body: b"9\r\nab".into(), status: 200 };
    let cases: [(Server, i32, &[&str]); 7] = [
        (attached("a.txt", 6, reply("<html>Log in</html>")), 1, &["more than the 6 bytes", "a.txt"]),
        (attached("a.txt", 6, reply("hello")), 1, &["5 bytes instead of the 6", "a.txt"]),
        (attached("a.txt", 6, reply("")), 1, &["0 bytes instead of the 6"]),
        (attached("a.txt", 9, cut), 1, &["broke off"]),
        (attached("a.txt", 6, || status(302, Value::Null).header("Location", "/login.action")), 1, &["redirects"]),
        (attached("a.txt", 6, || status(403, json!({"message": "No"}))), 4, &["403: No"]),
        (attached("a.txt", 6, || status(401, Value::Null)), 3, &["does not accept the token"]),
    ];
    for (server, code, words) in cases {
        failed(&save_attachment("other-attachment", &server, "a.txt", "a.txt"), code, words);
        assert_eq!(files(&home), [""; 0], "{words:?}");
    }
    let server = attached("a\nb.txt", 6, reply("hello"));
    let out = save_attachment("other-attachment", &server, "a\nb.txt", "a.txt");
    failed(&out, 1, &["the attachment a b.txt was not saved"]);
    let server = attached("a.txt", 6, reply("hello\n"));
    let out = save_attachment("other-attachment", &server, "no.txt", "a.txt");
    failed(&out, 4, &["page 123 has no attachment \"no.txt\"", "read page attachments"]);
    // A server can take a blank name for none, and then gives any attachment.
    let out = save_attachment("other-attachment", &server, "", "a.txt");
    failed(&out, 4, &["page 123 has no attachment \"\""]);
    assert_eq!(server.lines().len(), 2);
}

/// Users allow `atldc read` for good, and anyone who can write in the wiki chooses the content.
#[test]
fn an_attachment_becomes_no_file_that_a_program_runs() {
    let home = clean("attachment-kinds");
    let server = attached("a.sh", 3, || Reply { body: "ls\n".into(), ..ok(Value::Null) });
    for file in
        ["a.sh", "conftest.py", "package.json", "Makefile", ".bashrc", ".txt", "a.txt/", "docs", "-", "a.txt.sh"]
    {
        let out = save_attachment("attachment-kinds", &server, "a.sh", file);
        failed(&out, 2, &["cannot save to", "add .bin"]);
        assert!(!home.join(file).exists(), "{file}");
    }
    assert_eq!(server.lines(), [""; 0]);
    fs::write(home.join("old.bin"), "mine").expect("file");
    symlink("nowhere", home.join("link.bin")).expect("link");
    for file in ["old.bin", "link.bin"] {
        failed(&save_attachment("attachment-kinds", &server, "a.sh", file), 2, &["exists already"]);
    }
    assert_eq!(server.lines(), [""; 0]);
    done(&save_attachment("attachment-kinds", &server, "a.sh", "a.sh.bin"));
    assert_eq!(files(&home), ["a.sh.bin", "link.bin", "old.bin"]);
    assert_eq!(fs::read_to_string(home.join("old.bin")).expect("file"), "mine");
}

/// An issue with the comments in `comments`, and an attached `b.png`.
fn commented(description: Value, comments: Value) -> Server {
    let total = comments.as_array().map(Vec::len);
    let issue = json!({"key": "PROJ-1", "names": {"environment": "Environment"}, "fields": {
        "summary": "Build fails", "description": description, "environment": "Linux",
        "attachment": [{"id": "7", "filename": "b.png"}], "comment": {"total": total, "comments": comments}
    }});
    Server::jira(move |path| match path {
        "/secure/attachment/7/b.png" => Reply { body: PNG.into(), ..ok(Value::Null) },
        _ => ok(issue.clone()),
    })
}

fn comment(id: &str, body: &str) -> Value {
    json!({"id": id, "author": {"name": "kim", "displayName": "Kim"}, "created": "2026-12-25", "body": body})
}

const ALL: [&str; 7] = ["read", "issue", "show", "PROJ-1", "--with-comments", "--save", "docs/a.b.md"];

#[test]
fn an_issue_is_saved_with_its_comments() {
    let home = clean("with-comments");
    let server =
        commented(json!("*One* !b.png!"), json!([comment("5", "Two !b.png! !c.png!"), comment("12", "Three")]));
    let out = run("with-comments", &lab(&server), &ALL);
    done(&out);
    let hash = |body: &str| format!("{:016x}", dc_markup::hash(body.as_bytes()));
    let expected = format!(
        "PROJ-1 Build fails
{}/browse/PROJ-1 (server lab)

Body hash: {}
Environment: not shown with --save
Comments: 2

Description (Markdown): saved to docs/a.b.md
Images: docs/b.png

[5] Kim (kim), 2026-12-25, body hash {} (Markdown): saved to docs/a.b-comment-5.md
Images: docs/b.png
Images not saved, as only attached SVG, PNG, JPEG, GIF, WebP and BMP files up to 64 MB with a valid file name can be: c.png

[12] Kim (kim), 2026-12-25, body hash {} (Markdown): saved to docs/a.b-comment-12.md
",
        server.url,
        hash("*One* !b.png!"),
        hash("Two !b.png! !c.png!"),
        hash("Three")
    );
    assert_eq!(out.stdout, expected);
    let read = |name: &str| fs::read_to_string(home.join("docs").join(name)).expect("Markdown");
    assert_eq!(read("a.b.md"), "**One** ![](b.png)\n");
    assert_eq!(read("a.b-comment-5.md"), "Two ![](b.png) ![](attachment:c.png)\n");
    assert_eq!(read("a.b-comment-12.md"), "Three\n");
    assert_eq!(files(&home.join("docs")), ["a.b-comment-12.md", "a.b-comment-5.md", "a.b.md", "b.png"]);
    assert_eq!(server.lines().len(), 3, "an image is fetched once: {:?}", server.lines());
}

#[test]
fn comments_are_saved_without_a_description() {
    let home = clean("only-comments");
    let server = commented(Value::Null, json!([comment("5", "Two")]));
    let out = run("only-comments", &lab(&server), &ALL);
    done(&out);
    assert!(out.stdout.contains("\nDescription: -, so docs/a.b.md was not made\nComments: 1\n"), "{}", out.stdout);
    assert_eq!(files(&home.join("docs")), ["a.b-comment-5.md"]);

    let out = run("only-comments", &lab(&commented(Value::Null, json!([]))), &ALL);
    failed(&out, 1, &["PROJ-1 has no description and no comments, so nothing was saved"]);
}

#[test]
fn comments_that_the_server_did_not_give_are_counted() {
    clean("some-comments");
    let fields = json!({"description": "One", "comment": {"total": 3, "comments": [comment("5", "Two")]}});
    let server = Server::start(move |_, _| ok(json!({"key": "PROJ-1", "fields": fields})));
    let out = run("some-comments", &lab(&server), &ALL);
    done(&out);
    assert!(out.stdout.contains("\nComments: 3, but the server did not give 2 of them\n"), "{}", out.stdout);
}

#[test]
fn an_issue_is_saved_with_all_comments_or_not_at_all() {
    let home = clean("comment-taken");
    fs::create_dir(home.join("docs")).expect("folder");
    fs::write(home.join("docs/a.b-comment-12.md"), "mine").expect("file");
    let server = commented(json!("One !b.png!"), json!([comment("5", "Two"), comment("12", "Three")]));
    failed(&run("comment-taken", &lab(&server), &ALL), 2, &["docs/a.b-comment-12.md exists already"]);
    let is_image = |line: &String| line.contains("/secure/");
    assert!(!server.lines().iter().any(is_image), "no image is fetched before: {:?}", server.lines());
    let server = commented(json!("One"), json!([comment("../../5", "Two")]));
    failed(&run("comment-taken", &lab(&server), &ALL), 1, &["comment without a valid id"]);
    assert_eq!(files(&home.join("docs")), ["a.b-comment-12.md"]);
    assert_eq!(files(&home), ["docs"]);
}

#[test]
fn an_issue_without_a_description_is_not_saved() {
    let home = clean("empty");
    let server = Server::start(|_, _| ok(json!({"key": "PROJ-1", "fields": {"summary": "a", "description": null}})));
    let out = run("empty", &lab(&server), &["read", "issue", "show", "PROJ-1", "--save", "a.md"]);
    failed(&out, 1, &["PROJ-1 has no description"]);
    assert_eq!(files(&home), [""; 0]);
}
