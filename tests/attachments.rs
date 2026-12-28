//! Runs the commands for the files that are attached to issues and pages, against servers of the test's own. The answers
//! have the shape that Jira 9.12 and Confluence 9.2 give.

mod common;

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, home, json_of, lab, ok, run, status};

/// The folder in which a test runs, without what an earlier run left there.
fn clean(name: &str) -> PathBuf {
    let home = home(name);
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).expect("folder");
    home
}

/// An attachment of an issue.
fn file(id: &str, name: &str, kind: Value, size: usize) -> Value {
    json!({
        "id": id, "filename": name, "mimeType": kind, "size": size, "created": "2026-12-28T11:00:53.057+0000",
        "author": {"name": "kim", "displayName": "Kim"}, "content": "http://elsewhere.example.com/x"
    })
}

/// In no order, as Jira gives them.
fn files() -> Value {
    json!([
        file("100", "보고 a\\b;1%.pdf", json!("application/pdf"), 12),
        file("11", "a.log", json!("text/plain"), 5),
        file("9", "a.log", json!("text/plain"), 70_000_000),
        file("12", "x\nId: 1.txt", Value::Null, 0),
    ])
}

const CONTENT: &[u8] = b"%PDF\0\xff\r\n\x1b[2J";

/// An issue with `files`, of which each request for content gets `content`.
fn issue_with(files: Value, content: impl Fn() -> Reply + Send + 'static) -> Server {
    Server::by_line(move |line, _| match line {
        "GET /rest/api/2/issue/PROJ-1?fields=summary%2Cattachment" => {
            ok(json!({"key": "PROJ-1", "fields": {"summary": "Login fails", "attachment": files}}))
        }
        line if line.starts_with("GET /secure/attachment/") => content(),
        _ => status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})),
    })
}

fn content(bytes: &'static [u8]) -> impl Fn() -> Reply + Send + 'static {
    move || Reply { body: bytes.into(), ..ok(Value::Null) }
}

fn save(name: &str, server: &Server, attachment: &str, file: &str) -> Out {
    run(name, &lab(server), &["read", "issue", "attachment", "PROJ-1", attachment, "--save", file])
}

#[test]
fn the_attachments_of_an_issue_are_listed_from_the_oldest() {
    let server = issue_with(files(), content(b""));
    let args = ["read", "issue", "attachments", "PROJ-1"];
    let out = run("list", &lab(&server), &args);
    done(&out);
    let by = "2026-12-28T11:00:53.057+0000, Kim (kim)";
    let expected = format!(
        "PROJ-1 Login fails
{}/browse/PROJ-1 (server lab)

Attachments: 4
TYPE | BYTES | ID | ADDED | NAME
text/plain | 70000000 | 9 | {by} | a.log
text/plain | 5 | 11 | {by} | a.log
- | 0 | 12 | {by} | x Id: 1.txt
application/pdf | 12 | 100 | {by} | 보고 a\\b;1%.pdf
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let answer = json_of(&run("list", &lab(&server), &[&args[..], &["--json"]].concat()));
    let ids: Vec<_> = answer["response"].as_array().expect("list").iter().map(|one| one["id"].clone()).collect();
    assert_eq!(ids, ["9", "11", "12", "100"]);
}

#[test]
fn an_issue_without_attachments_has_an_empty_list() {
    for none in [json!([]), Value::Null] {
        let server = issue_with(none, content(b""));
        let out = run("empty-list", &lab(&server), &["read", "issue", "attachments", "PROJ-1"]);
        done(&out);
        assert!(out.stdout.ends_with("\n\nAttachments: 0\n"), "{}", out.stdout);
        failed(&save("empty-list", &server, "a.log", "a.log"), 4, &["issue PROJ-1 has no attachment \"a.log\""]);
    }
}

#[test]
fn an_attachment_of_an_issue_is_saved_as_it_is() {
    let home = clean("saved");
    let server = issue_with(files(), content(CONTENT));
    let out = save("saved", &server, "보고 a\\b;1%.pdf", "new/report.PDF");
    done(&out);
    let expected = "Attachment 보고 a\\b;1%.pdf on issue PROJ-1 (server lab)

Id: 100
Type: application/pdf
Added: 2026-12-28T11:00:53.057+0000, Kim (kim)

File (12 bytes): saved to new/report.PDF
";
    assert_eq!(out.stdout, expected);
    assert_eq!(fs::read(home.join("new/report.PDF")).expect("file"), CONTENT);
    // Jira goes by the id, and refuses a URL with a `\` in it.
    let issue = "GET /rest/api/2/issue/PROJ-1?fields=summary%2Cattachment";
    assert_eq!(server.lines(), [issue, "GET /secure/attachment/100/file"]);

    let server = issue_with(files(), content(b""));
    done(&save("saved", &server, "12", "empty.txt"));
    assert_eq!(fs::read(home.join("empty.txt")).expect("file"), b"");
}

#[test]
fn of_several_with_one_name_the_newest_is_saved() {
    clean("newest");
    let server = issue_with(files(), content(b"hello"));
    let out = save("newest", &server, "a.log", "a.log");
    done(&out);
    let note = "\nId: 11\nType: text/plain\nAdded: 2026-12-28T11:00:53.057+0000, Kim (kim)\n\
                Others with this name, by id: 9\n\nFile (5 bytes): saved to a.log\n";
    assert!(out.stdout.ends_with(note), "{}", out.stdout);
    assert_eq!(server.lines()[1], "GET /secure/attachment/11/file");

    // The older one has another size, so what comes is not it.
    failed(&save("newest", &server, "9", "old.log"), 1, &["5 bytes instead of the 70000000", "a.log was not saved"]);
    assert_eq!(server.lines()[3], "GET /secure/attachment/9/file");
}

#[test]
fn an_attachment_that_an_issue_does_not_have_is_refused_with_those_that_it_has() {
    let home = clean("unknown");
    let server = issue_with(files(), content(CONTENT));
    let known = ["issue PROJ-1 has no attachment \"A.log\"", "a.log (9), a.log (11), x Id: 1.txt (12), 보고"];
    failed(&save("unknown", &server, "A.log", "a.log"), 4, &known);
    for file in ["a.sh", "a.txt/", "docs", ".txt"] {
        failed(&save("unknown", &server, "a.log", file), 2, &["cannot save to", "add .bin"]);
    }
    assert_eq!(server.lines().len(), 1);
    assert!(!home.join("a.log").exists());
}
