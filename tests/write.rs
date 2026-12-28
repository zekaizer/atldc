//! Runs `preview` and `write` against servers of the test's own. The answers have the shape that Jira 9.12 and
//! Confluence 9.2 give.

mod common;

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use common::{
    Reply, Request, Server, TOKEN, configure, done, failed, file, home, json_of, lab, lab_with_macros, ok, run,
    run_with, status,
};

const UNSURE: &str = "may have been created";
const PAGE: [&str; 7] = ["page", "create", "--space", "DEV", "--title", "Notes", "--body-file"];
const PAGE_COMMENT: [&str; 4] = ["page", "comment", "123", "--body-file"];
const ISSUE: [&str; 9] =
    ["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails", "--body-file"];
const ISSUE_COMMENT: [&str; 4] = ["issue", "comment", "PROJ-1", "--body-file"];

/// What the server says about the page or comment that it made.
fn made(kind: &str) -> Value {
    let webui =
        if kind == "page" { "/spaces/DEV/pages/456/Notes" } else { "/spaces/DEV/pages/123/N?focusedCommentId=456" };
    let title = if kind == "page" { "Notes" } else { "Re: N" };
    json!({"id": "456", "type": kind, "title": title, "_links": {"base": "https://wiki.lab.example.com", "webui": webui}})
}

fn made_issue() -> Reply {
    status(201, json!({"id": "10023", "key": "OPS-24", "self": "https://jira.lab.example.com/rest/api/2/issue/10023"}))
}

fn made_issue_comment() -> Reply {
    status(201, json!({"id": "10100", "author": {"name": "kim"}, "body": "Done in build 7"}))
}

fn parent(space: &str) -> Value {
    json!({"id": "11", "type": "page", "title": "Home", "space": {"key": space, "name": "Development"}})
}

/// Answers a POST with `reply`, and what comes before it as a server with the page 11 in space DEV.
fn answering(reply: impl Fn() -> Reply + Send + 'static) -> Server {
    Server::start(move |path, _| match path {
        "/rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "/rest/api/2/myself" => ok(json!({"name": "kim"})),
        path if path.starts_with("/rest/api/content?") => ok(json!({"results": [parent("DEV")], "size": 1})),
        path if path.contains("?expand=") => ok(parent("DEV")),
        _ => reply(),
    })
}

fn posts(server: &Server) -> usize {
    server.lines().iter().filter(|line| line.starts_with("POST ")).count()
}

/// The JSON of the only POST, which is the last request.
#[track_caller]
fn sent(server: &Server) -> Value {
    assert_eq!(posts(server), 1);
    let requests = server.requests.lock().expect("requests");
    let post = requests.last().expect("request");
    let head = post.head.to_ascii_lowercase();
    assert!(post.line.starts_with("POST ") && head.contains("\r\ncontent-type: application/json\r\n"), "{}", post.head);
    assert!(post.head.contains(&format!("uthorization: Bearer {TOKEN}\r\n")), "{}", post.head);
    serde_json::from_slice(&post.body).expect("JSON")
}

#[test]
fn a_new_page_is_sent_and_named() {
    let server = answering(|| ok(made("page")));
    let body = file("page", "Done in build 7\n");
    let out = run("page", &lab(&server), &[&["write"], &PAGE[..], &[&body, "--parent", "11"]].concat());
    done(&out);
    let content = json!({
        "type": "page", "title": "Notes", "space": {"key": "DEV"}, "ancestors": [{"id": "11"}],
        "body": {"storage": {"value": "<p>Done in build 7</p>", "representation": "storage"}}
    });
    assert_eq!(sent(&server), content);
    let lines = ["GET /rest/api/content/11?expand=space", "GET /rest/api/user/current", "POST /rest/api/content"];
    assert_eq!(server.lines(), lines);
    assert_eq!(
        out.stdout,
        "Created page 456 Notes\nhttps://wiki.lab.example.com/spaces/DEV/pages/456/Notes (server lab)\n"
    );
}

#[test]
fn a_comment_on_a_page_is_sent_and_named() {
    let server = answering(|| ok(made("comment")));
    let body = file("page-comment", "Done in build 7\n");
    let out = run("page-comment", &lab(&server), &[&["write"], &PAGE_COMMENT[..], &[&body]].concat());
    done(&out);
    let content = json!({
        "type": "comment", "container": {"id": "123", "type": "page"},
        "body": {"storage": {"value": "<p>Done in build 7</p>", "representation": "storage"}}
    });
    assert_eq!(sent(&server), content);
    assert_eq!(server.lines(), ["GET /rest/api/user/current", "POST /rest/api/content"]);
    assert_eq!(
        out.stdout,
        "Created comment 456 Re: N
https://wiki.lab.example.com/spaces/DEV/pages/123/N?focusedCommentId=456 (server lab)\n"
    );
}

/// As `answering`, with the comment 778 on the page 123.
fn commented() -> Server {
    Server::start(|path, _| match path.split('?').next().expect("path") {
        "/rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "/rest/api/content/778" => ok(json!({
            "id": "778", "type": "comment", "container": {"id": "123", "type": "page"}, "ancestors": [{"id": "700"}],
            "history": {"createdBy": {"username": "lee", "displayName": "Lee"}, "createdDate": "2026-12-20T01:00:00.000Z"}
        })),
        "/rest/api/content/123" => ok(json!({"id": "123", "type": "page", "title": "N"})),
        "/rest/api/content" => ok(made("comment")),
        _ => status(404, json!({"message": "No content found"})),
    })
}

#[test]
fn a_reply_names_the_comment_that_it_answers() {
    let server = commented();
    let body = file("reply", "Done in build 7\n");
    let reply = |grade| {
        let args = [&[grade], &PAGE_COMMENT[..], &[&body, "--reply-to", "778"]].concat();
        run("reply", &lab(&server), &args)
    };
    let out = reply("preview");
    done(&out);
    let about = "New comment
Page: 123
Reply to: 778, Lee (lee), 2026-12-20T01:00:00.000Z, reply to 700

Body (Confluence storage format):
<p>Done in build 7</p>
";
    assert!(out.stdout.ends_with(&format!("/\n\n{about}")), "{}", out.stdout);
    assert_eq!(posts(&server), 0);

    let out = reply("write");
    done(&out);
    let content = json!({
        "type": "comment", "container": {"id": "123", "type": "page"}, "ancestors": [{"id": "778"}],
        "body": {"storage": {"value": "<p>Done in build 7</p>", "representation": "storage"}}
    });
    assert_eq!(sent(&server), content);
    assert!(out.stdout.starts_with("Created comment 456 Re: N\n"), "{}", out.stdout);
}

#[test]
fn a_reply_to_a_comment_that_the_page_does_not_have_is_refused() {
    let server = commented();
    let body = file("no-reply", "Done in build 7\n");
    for grade in ["preview", "write"] {
        for (page, comment, code, reason) in [
            ("124", "778", 4, "page 124 has no comment 778"),
            ("123", "123", 4, "page 123 has no comment 123"),
            ("123", "779", 4, "No content found"),
            ("123", "x", 2, "id of a comment"),
        ] {
            let args = [grade, "page", "comment", page, "--body-file", &body, "--reply-to", comment];
            failed(&run("no-reply", &lab(&server), &args), code, &[reason]);
        }
    }
    assert_eq!(posts(&server), 0);
}

#[test]
fn a_preview_of_a_page_shows_all_and_sends_nothing() {
    let server = answering(|| ok(made("page")));
    let body = file("preview-page", "Done in **build** 7\n");
    let preview = |args: &[&str]| run("preview-page", &lab(&server), &[&["preview"], args, &[&body]].concat());
    let head =
        format!("Preview: nothing was sent. The same command with write sends this to server lab at {}/\n", server.url);
    let stored = "Body (Confluence storage format):\n<p>Done in <strong>build</strong> 7</p>\n";

    let out = preview(&[&["page", "create", "--parent", "11"], &PAGE[2..]].concat());
    done(&out);
    assert_eq!(out.stdout, format!("{head}\nNew page\nSpace: DEV\nTitle: Notes\nParent: 11\n\n{stored}"));
    let out = preview(&PAGE);
    done(&out);
    assert_eq!(out.stdout, format!("{head}\nNew page\nSpace: DEV\nTitle: Notes\n\n{stored}"));
    let out = preview(&PAGE_COMMENT);
    done(&out);
    assert_eq!(out.stdout, format!("{head}\nNew comment\nPage: 123\n\n{stored}"));
    assert_eq!(server.lines(), [""; 0]);
}

#[test]
fn a_new_issue_is_sent_and_named() {
    let body = file("issue", "Done in build 7\n");
    let mut fields = json!({"project": {"key": "OPS"}, "issuetype": {"name": "Bug"}, "summary": "Login fails"});
    for with_body in [false, true] {
        let server = answering(made_issue);
        let mut args = [&["write"], &ISSUE[..8]].concat();
        if with_body {
            args.extend(["--body-file", &body]);
            fields["description"] = json!("Done in build 7");
        }
        let out = run("issue", &lab(&server), &args);
        done(&out);
        assert_eq!(sent(&server), json!({"fields": fields}));
        assert_eq!(server.lines(), ["GET /rest/api/2/myself", "POST /rest/api/2/issue"]);
        let expected = format!("Created issue OPS-24 Login fails\n{}/browse/OPS-24 (server lab)\n", server.url);
        assert_eq!(out.stdout, expected);
    }
}

#[test]
fn a_new_issue_gets_the_fields_of_a_file() {
    let more = file("fields", r#"{"customfield_10001": {"value": "Core"}, "labels": ["a", "b"]}"#);
    let args = [&ISSUE[..8], &["--fields-file", &more]].concat();
    let server = answering(made_issue);
    let out = run("fields", &lab(&server), &[&["preview"], &args[..]].concat());
    done(&out);
    let shown = "Title: Login fails\ncustomfield_10001: {\"value\":\"Core\"}\nlabels: [\"a\",\"b\"]\n";
    assert!(out.stdout.ends_with(shown), "{}", out.stdout);
    assert_eq!(server.lines(), [""; 0]);

    done(&run("fields", &lab(&server), &[&["write"], &args[..]].concat()));
    let fields = json!({"project": {"key": "OPS"}, "issuetype": {"name": "Bug"}, "summary": "Login fails",
                        "customfield_10001": {"value": "Core"}, "labels": ["a", "b"]});
    assert_eq!(sent(&server), json!({"fields": fields}));
}

#[test]
fn a_sub_task_names_its_parent() {
    for by_url in [false, true] {
        let server = answering(made_issue);
        let url = format!("{}/browse/OPS-7", server.url);
        let args = [&ISSUE[..8], &["--parent", if by_url { &url } else { "OPS-7" }]].concat();
        let name = "sub-task";
        let out = run(name, &lab(&server), &[&["preview"], &args[..]].concat());
        done(&out);
        assert!(out.stdout.ends_with("\nTitle: Login fails\nParent: OPS-7\n"), "{}", out.stdout);
        assert_eq!(server.lines(), [""; 0]);

        done(&run(name, &lab(&server), &[&["write"], &args[..]].concat()));
        let fields = json!({"project": {"key": "OPS"}, "issuetype": {"name": "Bug"}, "summary": "Login fails",
                            "parent": {"key": "OPS-7"}});
        assert_eq!(sent(&server), json!({"fields": fields}));
    }
}

/// Jira does not say which issue it does not have.
#[test]
fn a_parent_that_is_not_there_is_named() {
    let server = answering(|| status(404, json!({"errorMessages": ["The issue no longer exists."], "errors": {}})));
    let args = [&["write"], &ISSUE[..8], &["--parent", "OPS-7"]].concat();
    let words = ["404: The issue no longer exists.; the parent is OPS-7"];
    failed(&run("no-parent", &lab(&server), &args), 4, &words);
    let args = [&["preview"], &ISSUE[..8], &["--parent", "that one"]].concat();
    failed(&run("no-parent", &lab(&server), &args), 2, &["\"that one\" is not an issue key"]);
}

#[test]
fn a_file_of_fields_that_cannot_be_used_is_refused_unsent() {
    let server = answering(made_issue);
    for (more, words) in [
        ("/nonexistent/fields.json".to_owned(), ["/nonexistent/fields.json", "No such file"]),
        (file("fields-list", "[1]"), ["write-fields-list.md", "JSON object"]),
        (file("fields-broken", "{\"a\": }"), ["write-fields-broken.md", "line 1"]),
        (file("fields-summary", "{\"summary\": \"x\"}"), ["write-fields-summary.md", "--title"]),
        (file("fields-description", "{\"description\": \"x\"}"), ["write-fields-description.md", "--body-file"]),
        (file("fields-parent", "{\"parent\": {\"key\": \"OPS-7\"}}"), ["write-fields-parent.md", "--parent"]),
    ] {
        for grade in ["preview", "write"] {
            let args = [&[grade], &ISSUE[..8], &["--fields-file", &more]].concat();
            failed(&run("bad-fields", &lab(&server), &args), 2, &words);
        }
    }
    assert_eq!(server.lines(), [""; 0]);
}

#[test]
fn a_comment_on_an_issue_is_sent_and_named() {
    let body = file("issue-comment", "Done in build 7\n");
    for by_url in [false, true] {
        let server = answering(made_issue_comment);
        let url = format!("{}/browse/PROJ-1?focusedCommentId=5", server.url);
        let issue = if by_url { &url } else { "PROJ-1" };
        let out = run("issue-comment", &lab(&server), &["write", "issue", "comment", issue, "--body-file", &body]);
        done(&out);
        assert_eq!(sent(&server), json!({"body": "Done in build 7"}));
        assert_eq!(server.lines(), ["GET /rest/api/2/myself", "POST /rest/api/2/issue/PROJ-1/comment"]);
        let url = format!("{}/browse/PROJ-1?focusedCommentId=10100", server.url);
        assert_eq!(out.stdout, format!("Created comment 10100 on PROJ-1\n{url} (server lab)\n"));
    }
}

#[test]
fn a_preview_of_an_issue_shows_all_and_sends_nothing() {
    let server = answering(made_issue);
    let body = file("preview-issue", "Done in build 7\n");
    let head =
        format!("Preview: nothing was sent. The same command with write sends this to server lab at {}/\n", server.url);
    let fields = "New issue\nProject: OPS\nType: Bug\nTitle: Login fails\n";
    for (args, shown) in [
        ([&ISSUE[..], &[&body]].concat(), format!("{fields}\nDescription (Jira wiki markup):\nDone in build 7\n")),
        (ISSUE[..8].to_vec(), fields.to_owned()),
        (
            [&ISSUE_COMMENT[..], &[&body]].concat(),
            "New comment\nIssue: PROJ-1\n\nBody (Jira wiki markup):\nDone in build 7\n".to_owned(),
        ),
    ] {
        let out = run("preview-issue", &lab(&server), &[&["preview"], &args[..]].concat());
        done(&out);
        assert_eq!(out.stdout, format!("{head}\n{shown}"));
    }
    assert_eq!(server.lines(), [""; 0]);
}

#[test]
fn json_has_the_request_that_write_sends_and_the_answer() {
    let plain = file("same-plain", "Done in build 7\n");
    let link = file("same-link", "Done in [build 7](7.md)\n");
    let with_parent = [&PAGE[..6], &["--parent", "11", "--body-file"]].concat();
    let (none, lost) = (Value::Null, json!("relative link"));
    for (args, body, path, answer, simplified) in [
        (&PAGE[..], &link, "/rest/api/content", ok(made("page")), &lost),
        (&with_parent, &plain, "/rest/api/content", ok(made("page")), &none),
        (&PAGE_COMMENT, &link, "/rest/api/content", ok(made("comment")), &lost),
        (&ISSUE, &plain, "/rest/api/2/issue", made_issue(), &none),
        (&ISSUE_COMMENT, &plain, "/rest/api/2/issue/PROJ-1/comment", made_issue_comment(), &none),
    ] {
        let response: Value = serde_json::from_slice(&answer.body).expect("JSON");
        let server = answering(move || status(answer.status, serde_json::from_slice(&answer.body).expect("JSON")));
        let call = |grade| json_of(&run("same", &lab(&server), &[&[grade], args, &[body, "--json"]].concat()));

        let preview = call("preview");
        assert_eq!(server.lines(), [""; 0]);
        let written = call("write");
        let url = format!("{}{path}", server.url);
        let request = json!({"method": "POST", "url": url, "body": sent(&server)});
        let expected = json!({"server": "lab", "request": request, "attachments": [], "simplified": simplified});
        assert_eq!(preview, expected);
        assert_eq!(server.lines().last(), Some(&format!("POST {path}")));
        assert_eq!(written, json!({"server": "lab", "response": response, "simplified": simplified}));
    }
}

#[test]
fn what_the_format_cannot_hold_is_named() {
    let server = answering(|| ok(made("comment")));
    let call = |grade: &str, body: &str, more: &[&str]| {
        run("lost", &lab(&server), &[&[grade], &PAGE_COMMENT[..], &[body], more].concat())
    };
    let body = file("lost", "[a](b.md)\n");
    let out = call("preview", &body, &[]);
    done(&out);
    let shown = "\nBody (Confluence storage format; simplified: relative link):\n<p>a</p>\n";
    assert!(out.stdout.ends_with(shown), "{}", out.stdout);
    let out = call("write", &body, &[]);
    done(&out);
    assert!(out.stdout.ends_with(" (server lab)\nsimplified: relative link\n"), "{}", out.stdout);

    let body = file("kept", "Done in build 7\n");
    for grade in ["preview", "write"] {
        assert_eq!(json_of(&call(grade, &body, &["--json"]))["simplified"], Value::Null);
    }
}

#[test]
fn a_body_can_come_from_stdin() {
    let server = answering(|| ok(made("comment")));
    for grade in ["preview", "write"] {
        let args = [&[grade], &PAGE_COMMENT[..], &["-"]].concat();
        done(&run_with("stdin", &lab(&server), &args, "Done in build 7"));
        failed(&run_with("stdin", &lab(&server), &args, " \n"), 2, &["stdin", "empty"]);
    }
    assert_eq!(sent(&server)["body"]["storage"]["value"], "<p>Done in build 7</p>");
}

#[test]
fn a_body_that_cannot_be_used_is_refused_unsent() {
    let server = answering(|| ok(made("page")));
    let deep = ">".repeat(1000) + " x";
    for (body, words) in [
        ("/nonexistent/note.md".to_owned(), ["/nonexistent/note.md", "No such file"]),
        (file("latin-1", b"caf\xe9"), ["write-latin-1.md", "UTF-8"]),
        (file("empty", ""), ["write-empty.md", "empty"]),
        (file("blank", " \n\t\n"), ["write-blank.md", "empty"]),
        (file("deep", deep), ["write-deep.md", "nested"]),
    ] {
        for grade in ["preview", "write"] {
            for command in [&PAGE[..], &PAGE_COMMENT, &ISSUE, &ISSUE_COMMENT] {
                failed(&run("bad-body", &lab(&server), &[&[grade], command, &[&body]].concat()), 2, &words);
            }
        }
    }
    assert_eq!(server.lines(), [""; 0]);
}

#[test]
fn a_target_that_names_no_page_or_issue_is_refused_unsent() {
    let server = answering(|| ok(made("page")));
    let body = file("bad-target", "Done in build 7");
    for grade in ["preview", "write"] {
        let comment = [grade, "page", "comment", "Notes", "--body-file", &body];
        failed(&run("bad-target", &lab(&server), &comment), 2, &["Notes", "page id"]);
        let create = [&[grade], &PAGE[..], &[&body, "--parent", "Home"]].concat();
        failed(&run("bad-target", &lab(&server), &create), 2, &["Home", "page id"]);
        let comment = [grade, "issue", "comment", "PROJ-1/../..", "--body-file", &body];
        failed(&run("bad-target", &lab(&server), &comment), 2, &["PROJ-1/../..", "issue key"]);
    }
    assert_eq!(server.lines(), [""; 0]);
}

/// Confluence answers this with a 500 that gives no reason.
#[test]
fn a_parent_that_is_no_page_is_refused() {
    let server = Server::start(|_, _| ok(json!({"id": "778", "type": "comment", "title": "Re: Home"})));
    let body = file("parent-comment", "x\n");
    let create = [&["write"], &PAGE[..], &[&body, "--parent", "778"]].concat();
    failed(&run("parent-comment", &lab(&server), &create), 4, &["778 is no page; its type is comment"]);
    assert_eq!(posts(&server), 0);
}

#[test]
fn a_parent_in_another_space_is_refused() {
    let server = answering(|| ok(made("page")));
    let body = file("space", "Done in build 7");
    let create = |space: &str| {
        let args =
            ["write", "page", "create", "--space", space, "--title", "T", "--parent", "11", "--body-file", &body];
        run("space", &lab(&server), &args)
    };
    failed(&create("OPS"), 2, &["11", "space DEV", "OPS"]);
    assert_eq!(server.lines(), ["GET /rest/api/content/11?expand=space"]);
    done(&create("dev"));
    assert_eq!(sent(&server)["space"]["key"], "dev");
}

#[test]
fn write_finds_the_id_of_a_page_that_a_url_names_by_its_title() {
    let server = answering(|| ok(made("page")));
    let body = file("titled", "Done in build 7");
    let url = format!("{}/display/DEV/Q%26A", server.url);
    let create = [&PAGE[..], &[&body, "--parent", &url]].concat();
    let comment = ["page", "comment", &url, "--body-file", &body];
    let unknown = "(write looks up the id of page \"Q&A\" in space DEV)";
    for (args, line) in [(&create[..], "Parent"), (&comment, "Page")] {
        let preview = |more: &[&str]| run("titled", &lab(&server), &[&["preview"], args, more].concat());
        let out = preview(&[]);
        done(&out);
        assert!(out.stdout.contains(&format!("\n{line}: {unknown}\n")), "{}", out.stdout);
        assert!(json_of(&preview(&["--json"]))["request"]["body"].to_string().contains("write looks up the id"));
    }
    assert_eq!(server.lines(), [""; 0]);

    let lines = [
        "GET /rest/api/content?spaceKey=DEV&title=Q%26A&expand=space",
        "GET /rest/api/user/current",
        "POST /rest/api/content",
    ];
    done(&run("titled", &lab(&server), &[&["write"], &create[..]].concat()));
    assert_eq!(server.lines(), lines);
    assert_eq!(sent(&server)["ancestors"], json!([{"id": "11"}]));
    let server = answering(|| ok(made("comment")));
    let url = format!("{}/display/DEV/Q%26A", server.url);
    done(&run("titled", &lab(&server), &["write", "page", "comment", &url, "--body-file", &body]));
    assert_eq!(server.lines(), lines);
    assert_eq!(sent(&server)["container"], json!({"id": "11", "type": "page"}));

    let server = Server::start(|_, _| ok(json!({"results": [], "size": 0})));
    let url = format!("{}/display/DEV/Gone", server.url);
    let out = run("titled", &lab(&server), &["write", "page", "comment", &url, "--body-file", &body]);
    failed(&out, 4, &["Gone", "DEV", "server lab"]);
    assert_eq!(posts(&server), 0);
}

#[test]
fn a_read_only_server_shows_previews_only() {
    let server = answering(|| ok(made("comment")));
    let config = format!("{}read_only = true\n", lab(&server));
    let body = file("read-only", "Done in build 7");
    let comment = |grade| run("read-only", &config, &[&[grade], &PAGE_COMMENT[..], &[&body]].concat());
    done(&comment("preview"));
    failed(&comment("write"), 2, &["server lab is read_only"]);
    assert_eq!(server.lines(), [""; 0]);
}

/// Runs `write page comment` against `server`.
fn write(name: &str, server: &Server) -> common::Out {
    let body = file(name, "Done in build 7");
    run(name, &lab(server), &[&["write"], &PAGE_COMMENT[..], &[&body]].concat())
}

/// Confluence before 9 takes a wrong token for no token. Where anyone may write, it would take the comment.
#[test]
fn nothing_is_sent_without_a_login() {
    let anonymous = || Reply { headers: vec![], ..ok(json!({"type": "anonymous", "displayName": "Anonymous"})) };
    let named = || ok(json!({"type": "anonymous", "displayName": "Anonymous"})).header("X-AUSERNAME", "anonymous");
    for reply in [anonymous, named, || status(401, json!({}))] {
        let server = Server::start(move |_, _| reply());
        let words = ["server lab does not accept the token ATLDC_LAB_CONFLUENCE_TOKEN"];
        failed(&write("login", &server), 3, &words);
        let out = run("login", &lab(&server), &[&["write"], &ISSUE[..8]].concat());
        failed(&out, 3, &["server lab does not accept the token ATLDC_LAB_JIRA_TOKEN"]);
        assert_eq!(posts(&server), 0);
    }
    let server = answering(|| status(401, json!({})));
    failed(&write("login", &server), 3, &["does not accept the token"]);
}

/// What comes after the POST could fail, and then hide that something was created.
#[test]
fn the_post_is_the_last_request() {
    let server = Server::start(|path, _| {
        let user = path.ends_with("/current");
        Reply { headers: vec![], ..ok(if user { json!({"type": "known"}) } else { made("comment") }) }
    });
    done(&write("last", &server));
    sent(&server);
}

#[test]
fn a_rate_limit_on_a_post_is_waited_out() {
    let busy = || status(429, json!({"message": "Rate limit exceeded"})).header("Retry-After", "0");
    // The question who the user is comes first.
    let server = Server::start(move |_, before| if (1..3).contains(&before) { busy() } else { ok(made("comment")) });
    done(&write("busy", &server));
    assert_eq!(posts(&server), 3);

    let server = answering(busy);
    let out = write("busy", &server);
    failed(&out, 5, &["rate limit", "server lab"]);
    assert!(!out.stderr.contains(UNSURE), "{}", out.stderr);
    assert_eq!(posts(&server), 3);
}

#[test]
fn a_post_that_may_have_worked_is_not_sent_again() {
    let html = || Reply { body: "<html>Sign in</html>".into(), ..ok(json!(0)) };
    for (server, reason) in [
        (answering(|| status(0, json!(0))), "no answer from server lab"),
        (answering(html), "not JSON"),
        (answering(|| status(500, json!({"message": "Boom"}))), "500: Boom"),
        (answering(|| status(504, json!(0))), "504"),
    ] {
        failed(&write("unsure", &server), 1, &[reason, UNSURE, "check the server before"]);
        assert_eq!(posts(&server), 1);
    }
}

/// Some proxies answer with 200 and an error of their own.
#[test]
fn an_answer_that_names_nothing_new_is_no_success() {
    let body = file("nothing-new", "x");
    // A list is the answer to an attachment only.
    for server in [answering(|| ok(json!({"code": "E403", "message": "Blocked"}))), answering(|| ok(json!([])))] {
        for args in [&PAGE[..], &PAGE_COMMENT, &ISSUE, &ISSUE_COMMENT] {
            let before = posts(&server);
            let out = run("nothing-new", &lab(&server), &[&["write"], args, &[&body]].concat());
            failed(&out, 1, &["server lab", "does not name", UNSURE]);
            assert_eq!(posts(&server) - before, 1);
        }
    }
}

/// The caller would else send it again.
#[cfg(target_os = "linux")]
#[test]
fn a_change_that_cannot_be_printed_is_no_failure_of_the_change() {
    let server = answering(made_issue);
    configure("full", &lab(&server));
    let on_a_full_disk = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_atldc"));
        let disk = File::options().write(true).open("/dev/full").expect("device");
        let out = command.args(args).env_clear().env("XDG_CONFIG_HOME", home("full")).stdout(disk).output();
        let out = out.expect("run");
        assert_eq!(out.status.code(), Some(1));
        String::from_utf8(out.stderr).expect("utf-8")
    };
    let problem = "error: cannot write the result: No space left on device (os error 28)";
    let made = format!("Created issue OPS-24 Login fails\n{}/browse/OPS-24 (server lab)\n", server.url);
    assert_eq!(
        on_a_full_disk(&[&["write"], &ISSUE[..8]].concat()),
        format!("{problem}; the change was made, so do not send it again:\n{made}")
    );
    assert_eq!(on_a_full_disk(&[&["preview"], &ISSUE[..8]].concat()), format!("{problem}\n"));
}

#[test]
fn a_refusal_of_the_server_has_its_code_and_reason() {
    let cases: [(u16, Value, i32, &[&str]); 3] = [
        (400, json!({"message": "Error parsing xhtml"}), 1, &["server lab answered 400", "Error parsing xhtml"]),
        (403, json!({"message": "No permission"}), 4, &["403", "No permission"]),
        (404, json!({"message": "No content found"}), 4, &["404", "No content found"]),
    ];
    for (code, body, exit, words) in cases {
        let server = answering(move || status(code, body.clone()));
        let out = write("refusal", &server);
        failed(&out, exit, words);
        assert!(!out.stderr.contains(UNSURE), "{}", out.stderr);
        assert_eq!(posts(&server), 1);
    }

    let errors = json!({"errorMessages": [], "errors": {"issuetype": "The issue type selected is invalid."}});
    let server = answering(move || status(400, errors.clone()));
    let out = run("refusal", &lab(&server), &[&["write"], &ISSUE[..8]].concat());
    let words = ["server lab answered 400: issuetype: The issue type selected is invalid.", "atldc read issue fields"];
    failed(&out, 1, &words);
}

#[test]
fn a_server_that_is_not_there_has_created_nothing() {
    // The servers of the other tests are at 127.0.0.1, so none of them can take over the port.
    let listener = TcpListener::bind("127.0.0.2:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let config = format!("[servers.lab]\nconfluence = \"http://{address}\"\n");
    let body = file("down", "Done in build 7");
    let write = || run("down", &config, &[&["write"], &PAGE_COMMENT[..], &[&body]].concat());
    // Goes away between the question who the user is and the POST.
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("connection");
        drop(listener);
        // A process that another test is just starting holds the port a moment longer.
        while TcpStream::connect(address).is_ok() {}
        let mut lines = BufReader::new(stream.try_clone().expect("stream")).lines();
        while lines.next().is_some_and(|line| !line.expect("line").is_empty()) {}
        let head = "HTTP/1.1 200 OK\r\nX-AUSERNAME: kim\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}";
        stream.write_all(head.as_bytes()).expect("answer");
    });
    for _ in 0..2 {
        let out = write();
        failed(&out, 1, &["cannot reach server lab"]);
        assert!(!out.stderr.contains(UNSURE), "{}", out.stderr);
    }
    server.join().expect("server");
}

/// A drawing that the conversion leaves as it is.
fn svg(width: u32) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="40"><rect width="9" height="9"/></svg>"#)
}

const TWO: &str = "Done in build 7\n\n![a](그림.svg)\n\n![b](표.svg)\n";

/// A body for --body-file with 그림.svg (width 120) and 표.svg (width 240) beside it.
fn drawn(name: &str, markdown: &str) -> String {
    let dir = home(name);
    fs::create_dir_all(&dir).expect("directory");
    for (file, content) in [("note.md", markdown), ("그림.svg", &svg(120)), ("표.svg", &svg(240))] {
        fs::write(dir.join(file), content).expect("file");
    }
    dir.join("note.md").to_str().expect("path").to_owned()
}

/// The first name of an attachment made from the file `stem`.svg in `text`.
#[track_caller]
fn name_in<'a>(stem: &str, text: &'a str) -> &'a str {
    let at = text.find(&format!("{stem}-")).unwrap_or_else(|| panic!("no attachment {stem} in {text}"));
    let name = &text[at..at + text[at..].find(".svg").expect("end of the name") + 4];
    let hash = &name[stem.len() + 1..name.len() - 4];
    assert!(hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
    name
}

/// The name, the media type and the content of the file that `request` attaches.
#[track_caller]
fn attached(request: &Request) -> (String, String, Vec<u8>) {
    let Request { line, head, body } = request;
    assert!(line.starts_with("POST ") && line.contains("/attachment"), "{line}");
    let value = |name: &str| {
        let mut lines = head.lines().filter_map(|line| line.split_once(": "));
        lines.find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value)
    };
    assert_eq!(value("X-Atlassian-Token"), Some("no-check"), "{head}");
    assert_eq!(value("Authorization"), Some(&*format!("Bearer {TOKEN}")), "{head}");
    let boundary = value("Content-Type").and_then(|kind| kind.strip_prefix("multipart/form-data; boundary="));
    let boundary = boundary.expect("boundary");
    let part = body.strip_prefix(format!("--{boundary}\r\n").as_bytes());
    let part = part.and_then(|part| part.strip_suffix(format!("\r\n--{boundary}--\r\n").as_bytes())).expect("one part");
    assert!(!part.windows(boundary.len()).any(|bytes| bytes == boundary.as_bytes()), "{part:?}");
    let end = part.windows(4).position(|bytes| bytes == b"\r\n\r\n").expect("head of the part");
    let part_head = str::from_utf8(&part[..end]).expect("text");
    let name = part_head.split('"').nth(3).expect("file name");
    let (disposition, media_type) = part_head.split_once("\r\nContent-Type: ").expect("media type");
    assert_eq!(disposition, format!("Content-Disposition: form-data; name=\"file\"; filename=\"{name}\""));
    (name.to_owned(), media_type.to_owned(), part[end + 4..].to_owned())
}

/// Takes a page, a comment or an issue with images. `special` can answer in its place: it gets the path with its query.
fn attaching(special: impl Fn(&str) -> Option<Reply> + Send + 'static) -> Server {
    let usual = |path: &str| match path {
        "/rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "/rest/api/content/11?expand=space" => ok(parent("DEV")),
        "/rest/api/content?spaceKey=DEV&title=Notes" => ok(json!({"results": [], "size": 0})),
        "/rest/api/content" => ok(json!({"id": "456", "status": "draft"})),
        "/rest/api/content/456?status=draft" => ok(made("page")),
        path if path.contains("/child/attachment") => ok(json!({"results": [], "size": 0})),
        "/rest/api/2/myself" => ok(json!({"name": "kim"})),
        "/rest/api/2/issue" => made_issue(),
        "/rest/api/2/issue/PROJ-1?fields=attachment" => ok(json!({"key": "PROJ-1", "fields": {"attachment": []}})),
        "/rest/api/2/issue/PROJ-1/comment" => made_issue_comment(),
        path if path.ends_with("/attachments") => ok(json!([])),
        _ => status(404, json!({"message": "Not in this test"})),
    };
    Server::start(move |path, _| special(path).unwrap_or_else(|| usual(path)))
}

/// The JSON that the request `line` sent.
#[track_caller]
fn sent_to(server: &Server, line: &str) -> Value {
    let requests = server.requests.lock().expect("requests");
    let request = requests.iter().find(|request| request.line == line).expect(line);
    assert!(request.head.to_ascii_lowercase().contains("\r\ncontent-type: application/json\r\n"), "{}", request.head);
    serde_json::from_slice(&request.body).expect("JSON")
}

/// The files that were attached, in their order.
fn all_files(server: &Server) -> Vec<(String, String, Vec<u8>)> {
    let requests = server.requests.lock().expect("requests");
    requests.iter().filter(|request| request.head.contains("multipart")).map(attached).collect()
}

/// As `all_files`, where all are SVG.
fn files(server: &Server) -> Vec<(String, String)> {
    let svg = |(name, media_type, content): (String, String, Vec<u8>)| {
        assert_eq!(media_type, "image/svg+xml");
        (name, String::from_utf8(content).expect("SVG"))
    };
    all_files(server).into_iter().map(svg).collect()
}

fn encoded(name: &str) -> String {
    url::form_urlencoded::byte_serialize(name.as_bytes()).collect()
}

#[test]
fn a_page_is_a_draft_until_it_has_its_images() {
    let server = attaching(|_| None);
    let body = drawn("draft", TWO);
    let out = run("draft", &lab(&server), &[&["write"], &PAGE[..], &[&body, "--parent", "11"]].concat());
    done(&out);
    let lines = [
        "GET /rest/api/content/11?expand=space",
        "GET /rest/api/content?spaceKey=DEV&title=Notes",
        "GET /rest/api/user/current",
        "POST /rest/api/content",
        "POST /rest/api/content/456/child/attachment?status=draft",
        "POST /rest/api/content/456/child/attachment?status=draft",
        "PUT /rest/api/content/456?status=draft",
    ];
    assert_eq!(server.lines(), lines);

    let draft = sent_to(&server, lines[3]);
    let stored = draft["body"]["storage"]["value"].as_str().expect("body");
    let (first, second) = (name_in("그림", stored), name_in("표", stored));
    assert_eq!(files(&server), [(first.to_owned(), svg(120)), (second.to_owned(), svg(240))]);
    let body = json!({"storage": {"value": stored, "representation": "storage"}});
    let expected = json!({
        "type": "page", "title": "Notes", "space": {"key": "DEV"}, "ancestors": [{"id": "11"}], "body": body,
        "status": "draft"
    });
    assert_eq!(draft, expected);
    // The server keeps the parent of the draft.
    let expected = json!({
        "type": "page", "title": "Notes", "space": {"key": "DEV"}, "body": body, "status": "current",
        "version": {"number": 1}
    });
    assert_eq!(sent_to(&server, lines[6]), expected);

    let url = "https://wiki.lab.example.com/spaces/DEV/pages/456/Notes";
    assert_eq!(out.stdout, format!("Created page 456 Notes\n{url} (server lab)\nattached: {first}, {second}\n"));
}

/// A request by its path and its number among those to this path, with the answer to it.
type Failing = (&'static str, usize, fn() -> Reply);

/// As `attaching`, for a Confluence with collaborative editing off: it takes a draft and images for it, but publishes none.
fn without_shared_drafts(failing: Option<Failing>) -> Server {
    let seen = RefCell::new(Vec::new());
    attaching(move |path| {
        seen.borrow_mut().push(path.to_owned());
        let nth = seen.borrow().iter().filter(|known| *known == path).count();
        match (path, nth) {
            _ if failing.is_some_and(|(step, number, _)| (step, number) == (path, nth)) => failing.map(|(.., f)| f()),
            (PUBLISH, 1) => Some(status(404, json!({"message": "Could not find draft content with id of 456."}))),
            (PUBLISH, _) => Some(Reply { status: 204, body: vec![], ..ok(json!(null)) }),
            (DRAFT, 2) => {
                let mut page = made("page");
                page["id"] = json!("789");
                Some(ok(page))
            }
            _ => None,
        }
    })
}

#[test]
fn a_page_comes_before_its_images_where_no_draft_can_be_published() {
    let server = without_shared_drafts(None);
    let body = drawn("no-drafts", TWO);
    let out = run("no-drafts", &lab(&server), &[&["write"], &PAGE[..], &[&body, "--parent", "11"]].concat());
    done(&out);
    let lines = [
        "GET /rest/api/content/11?expand=space",
        "GET /rest/api/content?spaceKey=DEV&title=Notes",
        "GET /rest/api/user/current",
        "POST /rest/api/content",
        "POST /rest/api/content/456/child/attachment?status=draft",
        "POST /rest/api/content/456/child/attachment?status=draft",
        "PUT /rest/api/content/456?status=draft",
        "DELETE /rest/api/content/456?status=draft",
        "POST /rest/api/content",
        "POST /rest/api/content/789/child/attachment",
        "POST /rest/api/content/789/child/attachment",
    ];
    assert_eq!(server.lines(), lines);

    let files = files(&server);
    assert_eq!(files[..2], files[2..]);
    let requests = server.requests.lock().expect("requests");
    let [draft, page] = [3, 8].map(|i| serde_json::from_slice::<Value>(&requests[i].body).expect("JSON"));
    let mut expected = draft;
    expected.as_object_mut().expect("page").remove("status");
    assert_eq!(page, expected);
    let (first, second) = (&files[0].0, &files[1].0);
    let url = "https://wiki.lab.example.com/spaces/DEV/pages/456/Notes";
    assert_eq!(out.stdout, format!("Created page 789 Notes\n{url} (server lab)\nattached: {first}, {second}\n"));
}

#[test]
fn a_comment_on_a_page_comes_after_its_images() {
    let server = attaching(|path| {
        if path == "/rest/api/content" {
            return Some(ok(made("comment")));
        }
        // The page has 그림 already.
        let known = path.contains("?filename=%EA%B7%B8%EB%A6%BC-");
        known.then(|| ok(json!({"results": [{"id": "att9"}], "size": 1})))
    });
    let body = drawn("page-images", TWO);
    let out = run("page-images", &lab(&server), &[&["write"], &PAGE_COMMENT[..], &[&body]].concat());
    done(&out);
    let sent = sent_to(&server, "POST /rest/api/content");
    assert_eq!(sent["container"], json!({"id": "123", "type": "page"}));
    let stored = sent["body"]["storage"]["value"].as_str().expect("body");
    let (first, second) = (name_in("그림", stored), name_in("표", stored));
    let lines = [
        format!("GET /rest/api/content/123/child/attachment?filename={}", encoded(first)),
        format!("GET /rest/api/content/123/child/attachment?filename={}", encoded(second)),
        "GET /rest/api/user/current".to_owned(),
        "POST /rest/api/content/123/child/attachment".to_owned(),
        "POST /rest/api/content".to_owned(),
    ];
    assert_eq!(server.lines(), lines);
    assert_eq!(files(&server), [(second.to_owned(), svg(240))]);
    assert!(out.stdout.starts_with("Created comment 456 Re: N\n"), "{}", out.stdout);
    assert!(out.stdout.ends_with(&format!(" (server lab)\nattached: {first}, {second}\n")), "{}", out.stdout);
}

#[test]
fn a_comment_on_an_issue_comes_after_its_images() {
    let body = drawn("issue-images", TWO);
    let args = [&ISSUE_COMMENT[..], &[&body]].concat();
    let empty = attaching(|_| None);
    let out = run("issue-images", &lab(&empty), &[&["write"], &args[..]].concat());
    done(&out);
    let lines = [
        "GET /rest/api/2/issue/PROJ-1?fields=attachment",
        "GET /rest/api/2/myself",
        "POST /rest/api/2/issue/PROJ-1/attachments",
        "POST /rest/api/2/issue/PROJ-1/attachments",
        "POST /rest/api/2/issue/PROJ-1/comment",
    ];
    assert_eq!(empty.lines(), lines);
    let text = sent_to(&empty, lines[4])["body"].as_str().expect("body").to_owned();
    let (first, second) = (name_in("그림", &text).to_owned(), name_in("표", &text).to_owned());
    assert_eq!(files(&empty), [(first.clone(), svg(120)), (second.clone(), svg(240))]);
    let end = format!(" (server lab)\nattached: {first}, {second}\n");
    assert!(
        out.stdout.starts_with("Created comment 10100 on PROJ-1\n") && out.stdout.ends_with(&end),
        "{}",
        out.stdout
    );

    let known = first.clone();
    let server = attaching(move |path| {
        let attachments = json!([{"filename": "old.png"}, {"filename": known}]);
        path.ends_with("?fields=attachment")
            .then(|| ok(json!({"key": "PROJ-1", "fields": {"attachment": attachments}})))
    });
    let out = run("issue-images", &lab(&server), &[&["write"], &args[..]].concat());
    done(&out);
    assert_eq!(files(&server), [(second, svg(240))]);
    assert!(out.stdout.ends_with(&end), "{}", out.stdout);
}

#[test]
fn an_issue_gets_its_images_once_it_has_a_key() {
    let server = attaching(|_| None);
    let body = drawn("new-issue-images", TWO);
    let out = run("new-issue-images", &lab(&server), &[&["write"], &ISSUE[..], &[&body]].concat());
    done(&out);
    let lines = [
        "GET /rest/api/2/myself",
        "POST /rest/api/2/issue",
        "POST /rest/api/2/issue/OPS-24/attachments",
        "POST /rest/api/2/issue/OPS-24/attachments",
    ];
    assert_eq!(server.lines(), lines);
    let fields = sent_to(&server, lines[1])["fields"].take();
    let text = fields["description"].as_str().expect("description");
    let (first, second) = (name_in("그림", text), name_in("표", text));
    assert_eq!(files(&server), [(first.to_owned(), svg(120)), (second.to_owned(), svg(240))]);
    let expected = format!(
        "Created issue OPS-24 Login fails\n{}/browse/OPS-24 (server lab)\nattached: {first}, {second}\n",
        server.url
    );
    assert_eq!(out.stdout, expected);
}

/// `write` then sends the same, and `response` is the answer about the page, comment or issue.
#[test]
fn a_preview_with_images_sends_nothing_and_names_them() {
    let body = drawn("preview-images", TWO);
    for (args, path, answer) in [
        (&PAGE[..], "PUT /rest/api/content/456?status=draft", made("page")),
        (&PAGE_COMMENT, "POST /rest/api/content", made("comment")),
        (&ISSUE, "POST /rest/api/2/issue", json!({"id": "10023", "key": "OPS-24"})),
        (&ISSUE_COMMENT, "POST /rest/api/2/issue/PROJ-1/comment", json!({"id": "10100"})),
    ] {
        let last = answer.clone();
        let server = attaching(move |known| path.ends_with(&format!(" {known}")).then(|| ok(last.clone())));
        let call =
            |grade, more: &[&str]| run("preview-images", &lab(&server), &[&[grade], args, &[&body], more].concat());
        let text = call("preview", &[]);
        done(&text);
        let preview = json_of(&call("preview", &["--json"]));
        assert_eq!(server.lines(), [""; 0]);

        let written = json_of(&call("write", &["--json"]));
        assert_eq!(written, json!({"server": "lab", "response": answer, "simplified": preview["simplified"]}));
        let request = &preview["request"];
        let sent = sent_to(&server, path);
        for part in ["type", "title", "space", "container", "body", "fields"] {
            assert_eq!(request["body"][part], sent[part], "{part}");
        }
        assert_eq!(request["method"], "POST");
        let shown = request["body"].to_string();
        let (first, second) = (name_in("그림", &shown), name_in("표", &shown));
        let attachments = json!([{"name": first, "content": svg(120)}, {"name": second, "content": svg(240)}]);
        assert_eq!(preview["attachments"], attachments);
        assert_eq!(files(&server), [(first.to_owned(), svg(120)), (second.to_owned(), svg(240))]);
        let bytes = svg(120).len();
        let line = format!("\nAttachments: {first} ({bytes} bytes), {second} ({bytes} bytes)\n\n");
        assert!(text.stdout.contains(&line), "{}", text.stdout);
    }
}

#[test]
fn a_title_that_the_space_has_is_refused_before_a_draft() {
    let server = attaching(|path| path.contains("&title=").then(|| ok(json!({"results": [{"id": "77"}], "size": 1}))));
    let body = drawn("taken", TWO);
    let out = run("taken", &lab(&server), &[&["write"], &PAGE[..], &[&body]].concat());
    failed(&out, 2, &["space DEV", "\"Notes\"", "77"]);
    assert_eq!(server.lines(), ["GET /rest/api/content?spaceKey=DEV&title=Notes"]);
}

/// Runs `write page comment` with `markdown`, which stands beside the files of `drawn`.
fn write_drawn(name: &str, server: &Server, markdown: &str) -> common::Out {
    let body = drawn(name, markdown);
    run(name, &lab(server), &[&["write"], &PAGE_COMMENT[..], &[&body]].concat())
}

#[test]
fn an_image_is_read_from_beside_the_body() {
    let server = attaching(|_| None);
    drawn("beside", "");
    let below = home("beside").join("docs");
    fs::create_dir_all(below.join("img")).expect("directory");
    fs::write(below.join("img/그림 1.svg"), svg(360)).expect("image");
    let body = below.join("note.md");
    fs::write(&body, "![a](img/%EA%B7%B8%EB%A6%BC%201.svg)\n\n![b](../표.svg)\n").expect("body file");
    // atldc runs in the directory above.
    let args = ["write", "page", "comment", "123", "--body-file"];
    done(&run("beside", &lab(&server), &[&args[..], &["docs/note.md"]].concat()));
    let contents: Vec<String> = files(&server).into_iter().map(|(_, content)| content).collect();
    assert_eq!(contents, [svg(360), svg(240)]);

    let server = attaching(|_| None);
    done(&run_with("beside", &lab(&server), &[&args[..], &["-"]].concat(), "![a](그림.svg)"));
    assert_eq!(files(&server).len(), 1);
}

#[test]
fn an_image_that_cannot_be_read_is_named_as_lost() {
    let server = answering(|| ok(made("comment")));
    drawn("unread", "");
    fs::write(home("unread").join("latin-1.svg"), b"<svg>caf\xe9</svg>").expect("image");
    let out = write_drawn("unread", &server, "![a](gone.svg) ![b](latin-1.svg)");
    done(&out);
    assert!(out.stdout.ends_with(" (server lab)\nsimplified: image gone.svg not found or not readable, image latin-1.svg not readable as an image\n"), "{}", out.stdout);
    assert_eq!(server.lines(), ["GET /rest/api/user/current", "POST /rest/api/content"]);
}

#[test]
fn an_image_that_is_shown_twice_is_attached_once() {
    let server = attaching(|_| None);
    let out = write_drawn("twice", &server, "![a](그림.svg)\n\n![b](그림.svg)\n");
    done(&out);
    assert_eq!(files(&server).len(), 1);
    assert_eq!(server.lines().len(), 4);
    let (_, names) = out.stdout.split_once("attached: ").expect("names");
    assert_eq!(names.trim_end(), files(&server)[0].0);
}

/// The files are the starts of a wide and of a tall PNG, which say the size.
#[test]
fn a_large_image_gets_a_width_that_fits_a_page() {
    let png = |width: u32, height: u32| {
        [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..], &width.to_be_bytes(), &height.to_be_bytes()].concat()
    };
    let body = drawn("large", "![](wide.png)\n\n![](tall.png)\n\n![](표.svg)\n\n![|1200](wide.png)\n");
    for (name, content) in [("wide.png", png(2560, 1440)), ("tall.png", png(1170, 2532))] {
        fs::write(home("large").join(name), content).expect("file");
    }
    for (args, path, form) in [
        (&PAGE_COMMENT[..], "POST /rest/api/content", "ac:width=\\\""),
        (&ISSUE_COMMENT, "POST /rest/api/2/issue/PROJ-1/comment", "|width="),
    ] {
        let server = attaching(|path| (path == "/rest/api/content").then(|| ok(made("comment"))));
        done(&run("large", &lab(&server), &[&["write"], args, &[&body]].concat()));
        let sent = sent_to(&server, path).to_string();
        let widths = sent.split(form).skip(1).map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next());
        assert_eq!(widths.map(Option::unwrap_or_default).collect::<Vec<_>>(), ["1000", "400", "240", "1200"], "{sent}");
    }
}

#[test]
fn a_mermaid_block_is_attached_as_an_image() {
    let block = "sequenceDiagram\n  앱->>서버: 로그인 & <b>\n";
    let markdown = format!("# 흐름\n\n```mermaid\n{block}```\n\n```java\nlet a = 1;\n```\n");
    for (args, path) in
        [(&PAGE_COMMENT[..], "POST /rest/api/content"), (&ISSUE_COMMENT, "POST /rest/api/2/issue/PROJ-1/comment")]
    {
        let answer = |path: &str| (path == "/rest/api/content").then(|| ok(made("comment")));
        let server = attaching(answer);
        let body = drawn("mermaid", &markdown);
        let out = run("mermaid", &lab(&server), &[&["write"], args, &[&body]].concat());
        done(&out);
        let sent = sent_to(&server, path).to_string();
        let name = name_in("mermaid", &sent);
        assert!(!sent.contains("sequenceDiagram") && sent.contains("let a = 1;"), "{sent}");
        assert!(out.stdout.ends_with(&format!("\nattached: {name}\n")), "{}", out.stdout);
        let [(attached, content)] = &files(&server)[..] else { panic!("not one file") };
        assert_eq!(attached, name);
        assert!(content.contains(">앱<") && content.contains(">서버<") && content.contains("로그인"), "{content}");
        let source = dc_markup::source(content.as_bytes()).expect("source");
        assert_eq!((source.info.as_str(), source.text.as_str()), ("mermaid", block));
    }
}

/// `#94A3B8` is the border of a box in the look of atldc, `#CDE498` the inside of one in Mermaid's theme `forest`.
#[test]
fn a_mermaid_block_has_the_look_of_atldc_or_the_theme_that_it_names() {
    let chart = "flowchart LR\n  A --> B\n";
    for (block, colors, absent) in [
        (chart.to_owned(), &["#94A3B8", "#FFFFFF"][..], "#ECECFF"),
        (format!("{chart}  style B fill:#FFE4E6\n"), &["#94A3B8", "#FFE4E6"], "#ECECFF"),
        (format!("---\nconfig:\n  theme: forest\n---\n{chart}"), &["#CDE498"], "#94A3B8"),
        (format!("%%{{init: {{\"theme\": \"forest\"}}}}%%\n{chart}"), &["#CDE498"], "#94A3B8"),
        (format!("---\nconfig:\n  theme: default\n---\n{chart}"), &["#ECECFF"], "#94A3B8"),
        (
            format!("---\nconfig:\n  theme: base\n  themeVariables:\n    primaryColor: \"#ABCDEF\"\n---\n{chart}"),
            &["#ABCDEF"],
            "#94A3B8",
        ),
    ] {
        let server = attaching(|_| None);
        done(&write_drawn("look", &server, &format!("```mermaid\n{block}```\n")));
        let [(_, content)] = &files(&server)[..] else { panic!("not one file for {block}") };
        let content = content.split("</metadata>").last().expect("drawing").to_uppercase();
        assert!(colors.iter().all(|color| content.contains(color)) && !content.contains(absent), "{block}{content}");
    }
}

#[test]
fn a_mermaid_block_with_an_error_stays_code() {
    let server = attaching(|_| None);
    for (block, problem) in [
        (
            "flowchart LR\n  A --> B\n  B[c --> D\n",
            "line 3 of the block: Diagram parse error (flowchart-v2): Unterminated node label (missing `]`)",
        ),
        (
            "flowchart LR\n  A -->\n\n",
            "line 2 of the block: Diagram parse error (flowchart-v2): unexpected end of input",
        ),
        ("flow\n", "no Mermaid diagram detected"),
        ("", "no Mermaid diagram detected"),
    ] {
        let body = drawn("mermaid-error", &format!("```mermaid\n{block}```\n"));
        let out = run("mermaid-error", &lab(&server), &[&["preview"], &PAGE[..], &[&body]].concat());
        done(&out);
        assert!(out.stdout.contains(&format!("mermaid block at line 1 not drawn: {problem}")), "{}", out.stdout);
        assert!(
            !out.stdout.contains("Attachments: ") && out.stdout.contains("<ac:structured-macro ac:name=\"code\">"),
            "{}",
            out.stdout
        );
    }
}

#[test]
fn an_image_can_hold_what_would_end_the_request() {
    let drawing = svg(120).replace("<rect", "<title>--atldc-0-- --atldc-1</title><rect");
    drawn("boundary", "");
    fs::write(home("boundary").join("그림2.svg"), &drawing).expect("image");
    let server = attaching(|_| None);
    done(&write_drawn("boundary", &server, "![a](그림2.svg)"));
    assert_eq!(files(&server)[0].1, drawing);
}

/// The start of a file of each kind, with its ending and media type. The bytes after it are no UTF-8, and the text could
/// end the request.
const KINDS: &[(&str, &str, &[u8])] = &[
    ("png", "image/png", b"\x89PNG\r\n\x1a\n\0\xff--atldc-0--\r\n"),
    ("jpg", "image/jpeg", b"\xff\xd8\xff\xe0\0\x10JFIF"),
    ("gif", "image/gif", b"GIF89a\x01\0\xff"),
    ("webp", "image/webp", b"RIFF\xff\0\0\0WEBPVP8 "),
    ("bmp", "image/bmp", b"BM\xff\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0"),
];

#[test]
fn an_image_of_another_kind_is_attached_as_it_is() {
    drawn("kinds", "");
    for (ending, media_type, content) in KINDS {
        fs::write(home("kinds").join(format!("화면.{ending}")), content).expect("image");
        let server = attaching(|_| None);
        let out = write_drawn("kinds", &server, &format!("![a](화면.{ending})\n\n![b](그림.svg)\n"));
        done(&out);
        let all = all_files(&server);
        let [(name, got_type, got), (_, second, _)] = &all[..] else { panic!("{ending}: {all:?}") };
        assert_eq!((&**got_type, &got[..], &**second), (*media_type, *content, "image/svg+xml"));
        assert!(name.starts_with("화면-") && name.ends_with(&format!(".{ending}")), "{name}");
        assert!(out.stdout.contains(&format!("attached: {name}, ")), "{}", out.stdout);
        assert!(!out.stdout.contains("simplified"), "{}", out.stdout);
    }
}

#[test]
fn the_json_of_a_preview_has_the_size_of_an_image_that_is_no_text() {
    drawn("sizes", "");
    let (_, _, png) = KINDS[0];
    fs::write(home("sizes").join("a.png"), png).expect("image");
    let body = drawn("sizes", "![a](a.png)\n\n![b](그림.svg)\n");
    let server = attaching(|_| None);
    let preview =
        json_of(&run("sizes", &lab(&server), &[&["preview"], &PAGE_COMMENT[..], &[&body], &["--json"]].concat()));
    let attachments = preview["attachments"].as_array().expect("attachments");
    assert_eq!(
        attachments[0]["name"].as_str().map(|name| name.starts_with("a-") && name.ends_with(".png")),
        Some(true)
    );
    assert_eq!((&attachments[0]["bytes"], &attachments[0]["content"]), (&json!(png.len()), &Value::Null));
    assert_eq!((&attachments[1]["bytes"], &attachments[1]["content"]), (&Value::Null, &json!(svg(120))));
}

/// What ends the request is found in one look at the image, whatever is in it.
#[test]
fn an_image_that_has_many_ends_of_requests_is_sent_at_once() {
    drawn("ends", "");
    let ends: String = (0..60_000).map(|number| format!("atldc-{number} ")).collect();
    let content = [KINDS[0].2, ends.as_bytes(), b"atldc-600009"].concat();
    fs::write(home("ends").join("a.png"), &content).expect("image");
    let server = attaching(|_| None);
    let start = Instant::now();
    done(&write_drawn("ends", &server, "![a](a.png)"));
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    assert!(all_files(&server)[0].2 == content);
}

/// The requests that change something, without their method.
fn changes(server: &Server) -> Vec<String> {
    let lines = server.lines().into_iter();
    lines.filter_map(|line| Some(line.strip_prefix("POST ").or(line.strip_prefix("PUT "))?.to_owned())).collect()
}

const DRAFT: &str = "/rest/api/content";
const DRAFT_IMAGE: &str = "/rest/api/content/456/child/attachment?status=draft";
const PUBLISH: &str = "/rest/api/content/456?status=draft";
const NEW_PAGE_IMAGE: &str = "/rest/api/content/789/child/attachment";
const PAGE_IMAGE: &str = "/rest/api/content/123/child/attachment";
const NEW_ISSUE: &str = "/rest/api/2/issue";
const NEW_ISSUE_IMAGE: &str = "/rest/api/2/issue/OPS-24/attachments";
const ISSUE_IMAGE: &str = "/rest/api/2/issue/PROJ-1/attachments";
const NEW_COMMENT: &str = "/rest/api/2/issue/PROJ-1/comment";

/// Runs `args` with two images. The request number `nth` to `path` is answered with `answer`, and must be the last.
/// Gives the error.
#[track_caller]
fn stopped(name: &str, args: &[&str], path: &'static str, nth: usize, code: i32, answer: fn() -> Reply) -> String {
    let count = Cell::new(0);
    let server = attaching(move |known| {
        count.set(count.get() + usize::from(known == path));
        (known == path && count.get() == nth).then(answer)
    });
    let body = drawn(name, TWO);
    let out = run(name, &lab(&server), &[&["write"], args, &[&body]].concat());
    failed(&out, code, &["server lab"]);
    let changes = changes(&server);
    assert_eq!(changes.last().map(String::as_str), Some(path), "{changes:?}");
    assert_eq!(changes.iter().filter(|known| *known == path).count(), nth, "{changes:?}");
    out.stderr
}

fn refusal() -> Reply {
    status(403, json!({"message": "No permission"}))
}

#[track_caller]
fn says(error: &str, words: &[&str], not: &[&str]) {
    for word in words {
        assert!(error.contains(word), "{word:?} is not in: {error}");
    }
    for word in not {
        assert!(!error.contains(word), "{word:?} is in: {error}");
    }
}

#[test]
fn a_refusal_after_the_first_change_says_what_is_there() {
    let refused = |args, path, nth| stopped("refused", args, path, nth, 4, refusal);
    says(&refused(&PAGE, DRAFT, 1), &["403: No permission"], &["draft", "may have", "attached"]);
    for nth in [1, 2] {
        let missing = |error: &str| {
            says(error, &["403: No permission; not attached: ", "표-"], &["may have"]);
            assert_eq!(error.contains("그림-"), nth == 1, "{error}");
        };
        let error = refused(&PAGE, DRAFT_IMAGE, nth);
        missing(&error);
        says(&error, &["the page is not published", "draft 456"], &[]);
        let error = refused(&PAGE_COMMENT, PAGE_IMAGE, nth);
        missing(&error);
        says(&error, &["the comment was not created"], &[]);
        let error = refused(&ISSUE, NEW_ISSUE_IMAGE, nth);
        missing(&error);
        says(&error, &["issue OPS-24 was created", "do not create it again"], &[]);
        let error = refused(&ISSUE_COMMENT, ISSUE_IMAGE, nth);
        missing(&error);
        says(&error, &["the comment was not created"], &[]);
    }
    let error = refused(&PAGE, PUBLISH, 1);
    says(&error, &["403: No permission", "the page is not published", "draft 456"], &["may have", "not attached"]);
    for (args, path) in [(&PAGE_COMMENT, DRAFT), (&ISSUE_COMMENT, NEW_COMMENT)] {
        let error = refused(args, path, 1);
        says(&error, &["the images are attached", "the comment was not created"], &["may have"]);
    }
    says(&refused(&ISSUE, NEW_ISSUE, 1), &["403: No permission"], &["may have", "attached"]);
}

#[test]
fn a_change_that_may_have_worked_is_not_sent_again() {
    // Some proxies answer with 200 and an error of their own.
    let blocked = || ok(json!({"code": "E403", "message": "Blocked"}));
    for answer in [|| status(0, json!(0)), || status(502, json!(0)), blocked] {
        let unsure = |args, path| stopped("unsure-images", args, path, 1, 1, answer);
        says(&unsure(&PAGE, DRAFT), &["draft", UNSURE, "before you send it again"], &["not attached"]);
        for (args, path, rest) in [
            (&PAGE[..], DRAFT_IMAGE, "the page is not published"),
            (&PAGE_COMMENT, PAGE_IMAGE, "the comment was not created"),
            (&ISSUE, NEW_ISSUE_IMAGE, "issue OPS-24 was created"),
            (&ISSUE_COMMENT, ISSUE_IMAGE, "the comment was not created"),
        ] {
            let error = unsure(args, path);
            let first = name_in("그림", &error);
            says(&error, &[&format!("{first} may have been attached"), "not attached: 표-", rest], &[UNSURE]);
        }
        let error = unsure(&PAGE, PUBLISH);
        says(&error, &["page 456 may have been published", "before you send it again"], &["is not published"]);
        for (args, path) in [(&PAGE_COMMENT, DRAFT), (&ISSUE_COMMENT, NEW_COMMENT)] {
            says(&unsure(args, path), &[UNSURE, "images are attached"], &["was not created"]);
        }
        says(&unsure(&ISSUE, NEW_ISSUE), &[UNSURE, "images are not attached"], &[]);
    }
}

#[test]
fn a_failure_where_no_draft_can_be_published_says_what_is_there() {
    let failed_at = |path, nth, code, answer| {
        let server = without_shared_drafts(Some((path, nth, answer)));
        let body = drawn("no-drafts-failed", TWO);
        let out = run("no-drafts-failed", &lab(&server), &[&["write"], &PAGE[..], &[&body]].concat());
        failed(&out, code, &["server lab"]);
        let lines = server.lines();
        let last = lines.last().and_then(|line| line.split_once(' ')).expect("request");
        assert_eq!((last.1, lines.iter().filter(|line| line.ends_with(&format!(" {path}"))).count()), (path, nth));
        out.stderr
    };
    let error = failed_at(PUBLISH, 2, 4, refusal);
    says(&error, &["403: No permission", "the page is not published", "draft 456"], &["may have", "was created"]);
    let error = failed_at(DRAFT, 2, 4, refusal);
    says(&error, &["403: No permission"], &["draft", "may have", "was created"]);
    for nth in [1, 2] {
        let error = failed_at(NEW_PAGE_IMAGE, nth, 4, refusal);
        says(
            &error,
            &["not attached: ", "표-", "page 789 was created", "do not create it again"],
            &["draft", "may have"],
        );
        assert_eq!(error.contains("그림-"), nth == 1, "{error}");
    }
    for answer in [|| status(0, json!(0)), || status(502, json!(0))] {
        says(&failed_at(PUBLISH, 2, 1, answer), &["the page is not published", "draft 456"], &["was created"]);
        says(&failed_at(DRAFT, 2, 1, answer), &[UNSURE, "images are not attached"], &["draft"]);
        let error = failed_at(NEW_PAGE_IMAGE, 1, 1, answer);
        says(&error, &["may have been attached", "not attached: 표-", "page 789 was created"], &[UNSURE, "draft"]);
    }
}

#[test]
fn a_rate_limit_is_waited_out_at_every_step() {
    let busy = || status(429, json!({"message": "Rate limit exceeded"})).header("Retry-After", "0");
    let body = drawn("busy-images", TWO);
    let args = [&["write"], &PAGE[..], &[&body]].concat();
    // Every other change is refused.
    let taken = Cell::new(true);
    let server = attaching(move |path| {
        let change = [DRAFT, DRAFT_IMAGE, PUBLISH].contains(&path);
        (change && taken.replace(!taken.get())).then(busy)
    });
    done(&run("busy-images", &lab(&server), &args));
    let expected = [DRAFT, DRAFT, DRAFT_IMAGE, DRAFT_IMAGE, DRAFT_IMAGE, DRAFT_IMAGE, PUBLISH, PUBLISH];
    assert_eq!(changes(&server), expected);
    let sent = files(&server);
    assert!(sent[0] == sent[1] && sent[2] == sent[3] && sent[0] != sent[2], "{sent:?}");

    let server = attaching(move |path| (path == DRAFT_IMAGE).then(busy));
    let out = run("busy-images", &lab(&server), &args);
    failed(&out, 5, &["rate limit of server lab", "not attached: 그림-", "표-", "not published", "draft 456"]);
    assert_eq!(changes(&server), [DRAFT, DRAFT_IMAGE, DRAFT_IMAGE, DRAFT_IMAGE]);
}

#[test]
fn a_token_that_ends_midway_has_its_code() {
    let error = stopped("token-ends", &ISSUE, NEW_ISSUE_IMAGE, 1, 3, || status(401, json!({})));
    says(&error, &["does not accept the token ATLDC_LAB_JIRA_TOKEN", "issue OPS-24 was created"], &["may have"]);
}

#[test]
fn nothing_is_attached_without_a_login() {
    let anonymous = || Reply { headers: vec![], ..ok(json!({"type": "anonymous", "displayName": "Anonymous"})) };
    let body = drawn("login-images", TWO);
    for args in [&PAGE[..], &PAGE_COMMENT, &ISSUE, &ISSUE_COMMENT] {
        let server = Server::start(move |_, _| anonymous());
        failed(&run("login-images", &lab(&server), &[&["write"], args, &[&body]].concat()), 3, &["the token"]);
        assert_eq!(changes(&server), [""; 0]);
    }
}

const CONVERT: &str = "/rest/api/contentbody/convert/view";
const MACROS: &str = "```puml\n앱 -> 서버 : a <b>\n```\n\n```java\nlet a = 1;\n```\n\n![a](그림.svg)\n";

/// What a server says of a macro that it has, here one that needs a body.
fn macro_there() -> Reply {
    let html = "<div class=\"error\"><span class=\"error\">Error rendering macro 'plantuml'</span> </div>";
    ok(json!({"value": html, "representation": "view", "_expandable": {"content": ""}}))
}

fn macro_missing() -> Reply {
    let source = "/plugins/servlet/confluence/placeholder/unknown-macro?name=plantuml&amp;locale=en_GB&amp;version=2";
    let html = format!("<img class=\"wysiwyg-unknown-macro\" src=\"{source}\">");
    ok(json!({"value": html, "representation": "view", "_expandable": {"content": ""}}))
}

/// As `attaching`, for a server that answers the question for a macro with `reply`.
fn asked_for_a_macro(reply: impl Fn() -> Reply + Send + 'static) -> Server {
    attaching(move |path| (path == CONVERT).then(&reply))
}

#[test]
fn a_code_block_is_sent_as_the_macro_that_the_config_names() {
    let body = drawn("macro", MACROS);
    let code = "<ac:plain-text-body><![CDATA[앱 -> 서버 : a <b>]]></ac:plain-text-body>";
    let shown = format!("<ac:structured-macro ac:name=\"plantuml\">{code}</ac:structured-macro>");
    for args in [&PAGE[..], &PAGE_COMMENT] {
        let server = asked_for_a_macro(macro_there);
        let call = |grade| run("macro", &lab_with_macros(&server), &[&[grade], args, &[&body, "--json"]].concat());
        let preview = json_of(&call("preview"));
        assert_eq!(server.lines(), [""; 0]);
        let stored = &preview["request"]["body"]["body"];
        let text = stored["storage"]["value"].as_str().expect("body");
        assert!(text.starts_with(&shown) && text.contains("ac:name=\"language\">java<"), "{text}");

        json_of(&call("write"));
        assert_eq!(sent_to(&server, "POST /rest/api/content")["body"], *stored);
        let question = json!({"value": "<ac:structured-macro ac:name=\"plantuml\" />", "representation": "storage"});
        assert_eq!(sent_to(&server, &format!("POST {CONVERT}")), question);
        let changes = changes(&server);
        assert_eq!(changes.iter().position(|path| path == CONVERT), Some(0), "{changes:?}");
        assert_eq!(changes.iter().filter(|path| *path == CONVERT).count(), 1, "{changes:?}");
    }
}

/// Its page would show no diagram, and the next edit in a browser loses the code.
#[test]
fn a_macro_that_the_server_does_not_have_stops_the_write() {
    let config = home("no-macro").join("atldc/config.toml");
    let error = format!(
        "error: server lab has no macro plantuml, which confluence_macros in {} names for puml blocks; nothing was sent\n",
        config.display()
    );
    let body = drawn("no-macro", MACROS);
    for args in [&PAGE[..], &PAGE_COMMENT] {
        let server = asked_for_a_macro(macro_missing);
        let out = run("no-macro", &lab_with_macros(&server), &[&["write"], args, &[&body]].concat());
        failed(&out, 2, &[]);
        assert_eq!(out.stderr, error);
        assert_eq!(changes(&server), [CONVERT]);
    }
}

#[test]
fn a_server_is_asked_only_for_the_macros_of_a_page() {
    let server = asked_for_a_macro(macro_missing);
    let body = file("no-block", "`puml`\n\n```java\nlet a = 1;\n```\n");
    for args in [&PAGE[..], &PAGE_COMMENT] {
        done(&run("asked", &lab_with_macros(&server), &[&["write"], args, &[&body]].concat()));
    }
    let block = file("a-block", "```puml\n앱 -> 서버\n```\n");
    done(&run("asked", &lab(&server), &[&["write"], &PAGE_COMMENT[..], &[&block]].concat()));
    done(&run("asked", &lab_with_macros(&server), &[&["write"], &ISSUE_COMMENT[..], &[&block]].concat()));
    assert_eq!(changes(&server), [DRAFT, DRAFT, DRAFT, NEW_COMMENT]);
    let wiki = sent_to(&server, &format!("POST {NEW_COMMENT}"));
    assert!(wiki["body"].as_str().is_some_and(|text| text.starts_with("{code")), "{wiki}");

    let server = asked_for_a_macro(macro_there);
    let both = file("two-blocks", "```dot\na\n```\n\n```puml\nb\n```\n\n```dot\nc\n```\n");
    done(&run("asked", &lab_with_macros(&server), &[&["write"], &PAGE[..], &[&both]].concat()));
    let requests = server.requests.lock().expect("requests");
    let asked = requests.iter().filter(|request| request.line.ends_with(CONVERT));
    let asked: Vec<Value> = asked.map(|request| serde_json::from_slice(&request.body).expect("JSON")).collect();
    let names: Vec<_> = asked.iter().map(|question| &question["value"]).collect();
    let expected = ["a&amp;&lt;&quot;b", "plantuml"].map(|name| format!("<ac:structured-macro ac:name=\"{name}\" />"));
    assert_eq!(names, expected.each_ref());
}

#[test]
fn a_mermaid_block_is_a_macro_if_the_config_names_one() {
    let server = asked_for_a_macro(macro_there);
    let body = file("mermaid-macro", "```mermaid\nflowchart LR\n  a --> b\n```\n");
    let config = format!("{}[servers.lab.confluence_macros]\nmermaid = \"mermaid\"\n", lab(&server));
    done(&run("mermaid-macro", &config, &[&["write"], &PAGE_COMMENT[..], &[&body]].concat()));
    assert_eq!(changes(&server), [CONVERT, DRAFT]);
    let sent = sent_to(&server, &format!("POST {DRAFT}")).to_string();
    assert!(sent.contains("ac:name=\\\"mermaid\\\"") && sent.contains("flowchart LR"), "{sent}");
}

/// The question changes nothing, so its failure leaves nothing to look for.
#[test]
fn a_question_for_a_macro_that_fails_stops_the_write() {
    let html = || Reply { body: "<html>Sign in</html>".into(), ..ok(json!(0)) };
    let busy = || status(429, json!({"message": "Rate limit exceeded"})).header("Retry-After", "0");
    let anonymous = |path: &str| match path {
        CONVERT => Some(macro_missing().header("X-AUSERNAME", "anonymous")),
        "/rest/api/user/current" => Some(ok(json!({"type": "anonymous"})).header("X-AUSERNAME", "anonymous")),
        _ => None,
    };
    let body = drawn("question", MACROS);
    for (server, code, reason) in [
        (asked_for_a_macro(|| status(0, json!(0))), 1, "cannot reach"),
        (asked_for_a_macro(|| status(500, json!({"message": "Boom"}))), 1, "500: Boom"),
        (asked_for_a_macro(refusal), 4, "403: No permission"),
        (asked_for_a_macro(html), 1, "not JSON"),
        (asked_for_a_macro(|| ok(json!({"message": "Blocked"}))), 1, "has no \"value\""),
        (asked_for_a_macro(busy), 5, "rate limit"),
        (asked_for_a_macro(|| status(401, json!({}))), 3, "does not accept the token"),
        (attaching(anonymous), 3, "does not accept the token"),
    ] {
        for args in [&PAGE[..], &PAGE_COMMENT] {
            let out = run("question", &lab_with_macros(&server), &[&["write"], args, &[&body]].concat());
            failed(&out, code, &["server lab", reason, "; nothing was sent"]);
            says(&out.stderr, &[], &["may have", "has no macro"]);
        }
        assert!(changes(&server).iter().all(|path| path == CONVERT), "{:?}", changes(&server));
    }
}

#[test]
fn a_read_only_server_is_not_asked_for_a_macro() {
    let server = asked_for_a_macro(macro_there);
    let config = lab_with_macros(&server).replace("[servers.lab.", "read_only = true\n[servers.lab.");
    let body = file("read-only-macro", MACROS);
    let out = run("read-only-macro", &config, &[&["write"], &PAGE_COMMENT[..], &[&body]].concat());
    failed(&out, 2, &["server lab is read_only"]);
    assert_eq!(server.lines(), [""; 0]);
}

/// What the macro browser says of a macro. Each parameter is its name, its type and its values.
fn described(name: &str, body: &str, parameters: &[(&str, &str, &[&str])]) -> Reply {
    let parameter = |(key, kind, values): &(&str, &str, &[&str])| {
        let aliases = if *key == "colour" { vec!["color"] } else { vec![] };
        let values = if values.is_empty() { Value::Null } else { json!(values) };
        json!({"name": key, "type": {"name": kind}, "enumValues": values, "aliases": aliases, "multiple": *key == "include", "required": true})
    };
    let parameters: Vec<_> = parameters.iter().map(parameter).collect();
    let body = if body.is_empty() { Value::Null } else { json!({"bodyType": body}) };
    ok(
        json!({"details": {"macroName": name, "formDetails": {"macroName": name, "schemaVersion": 1, "body": body, "parameters": parameters}}}),
    )
}

/// As `attaching`, for a server that describes its macros. `web-widget` is another name of one of them.
fn with_described_macros() -> Server {
    attaching(|path| {
        let Some((_, name)) = path.split_once("/plugins/macrobrowser/browse-macros-details.action?id=") else {
            return (path == CONVERT).then(macro_missing);
        };
        Some(match name {
            "toc" => described(name, "NONE", &[("maxLevel", "int", &[]), ("type", "enum", &["list", "flat"])]),
            "status" => described(
                name,
                "NONE",
                &[("title", "string", &[]), ("colour", "enum", &["Grey", "Red\nGreen", "Blue"])],
            ),
            "contributors" => described(name, "NONE", &[("include", "enum", &["authors", "comments", "labels"])]),
            "pagetree" => described(
                name,
                "NONE",
                &[("root", "confluence-content", &[]), ("spaces", "spacekey", &[]), ("sort", "string", &[])],
            ),
            "include" => described(name, "NONE", &[("", "confluence-content", &[])]),
            "jira" => described(name, "", &[("server", "string", &[]), ("key", "string", &[])]),
            "info" | "details" => described(name, "RICH_TEXT", &[("title", "string", &[])]),
            "code" | "plantuml" => described(name, "PLAIN_TEXT", &[]),
            _ => ok(json!({"details": null})),
        })
    })
}

/// The macros that a server was asked for.
fn asked_macros(server: &Server) -> Vec<String> {
    let lines = server.lines();
    lines.iter().filter_map(|line| Some(line.split_once("-details.action?id=")?.1.to_owned())).collect()
}

#[test]
fn a_macro_is_sent_once_the_server_knows_it() {
    let text = "[macro toc]\n\n| a |\n| --- |\n| [macro status: color=Blue, title=A, B] |\n\n- [macro toc: type=flat]\n\n\
                [macro contributors: include=authors, labels] [macro jira: key=A-1, columns=key,type] `[macro x]` \\[macro y]\n";
    let body = file("own-macro", text);
    for args in [&PAGE[..], &PAGE_COMMENT] {
        let server = with_described_macros();
        let call = |grade| run("own-macro", &lab(&server), &[&[grade], args, &[&body, "--json"]].concat());
        let preview = json_of(&call("preview"));
        assert_eq!((server.lines(), &preview["simplified"]), (vec![], &Value::Null));
        let stored = &preview["request"]["body"]["body"];
        let shown = stored["storage"]["value"].as_str().expect("body");
        for part in [
            "<p><ac:structured-macro ac:name=\"toc\" /></p>",
            "<td><ac:structured-macro ac:name=\"status\"><ac:parameter ac:name=\"color\">Blue</ac:parameter>\
             <ac:parameter ac:name=\"title\">A, B</ac:parameter></ac:structured-macro></td>",
            ">[macro x]</code> [macro y]</p>",
        ] {
            assert!(shown.contains(part), "{part} not in {shown}");
        }
        done(&call("write"));
        assert_eq!(asked_macros(&server), ["toc", "status", "contributors", "jira"]);
        assert_eq!(changes(&server), [DRAFT]);
        assert_eq!(sent_to(&server, "POST /rest/api/content")["body"], *stored);
    }
}

#[test]
fn a_macro_that_the_server_cannot_show_stops_the_write() {
    let refused = |text: &str, config: &dyn Fn(&Server) -> String, problems: &[&str]| {
        let body = drawn("bad-macro", &format!("{text}\n\n![a](그림.svg)\n"));
        for args in [&PAGE[..], &PAGE_COMMENT] {
            let server = with_described_macros();
            let out = run("bad-macro", &config(&server), &[&["write"], args, &[&body]].concat());
            failed(&out, 2, &[]);
            let end = "\\[macro \u{2026}] stays text; nothing was sent\n";
            assert_eq!(out.stderr, format!("error: {}; {end}", problems.join("; ")));
            assert!(changes(&server).iter().all(|path| path == CONVERT), "{:?}", changes(&server));
        }
    };
    let plain: &dyn Fn(&Server) -> String = &|server| lab(server);
    for (text, problem) in [
        ("[macro tok]", "server lab has no macro tok"),
        ("[macro toc: maxlevel=2, type=flat]", "the macro toc has no parameter maxlevel (it has maxLevel, type)"),
        (
            "[macro status: colour=green]",
            "the macro status does not take colour=green (it takes Grey, Red Green, Blue)",
        ),
        (
            "[macro contributors: include=authors, editors]",
            "the macro contributors does not take include=authors, editors (it takes authors, comments, labels)",
        ),
        (
            "[macro pagetree: root=A]",
            "the parameter root of the macro pagetree is a page, which [macro \u{2026}] cannot name",
        ),
        (
            "[macro pagetree: spaces=A]",
            "the parameter spaces of the macro pagetree is a space, which [macro \u{2026}] cannot name",
        ),
        ("[macro include: page=A]", "the macro include has no parameter page (it has one without a name)"),
        (
            "[macro jira: jql=x]",
            "the macro jira has no parameter jql (it has server, key, columns, columnIds, maximumIssues, count)",
        ),
        ("[macro info]", "the macro info needs a body (> [!note] makes it)"),
        ("[macro code: a=b]", "the macro code needs a body (a code block makes it)"),
        ("[macro details]", "the macro details needs a body"),
        ("[macro plantuml]", "the macro plantuml needs a body"),
    ] {
        refused(text, plain, &[problem]);
    }
    refused(
        "[macro plantuml]",
        &|server| lab_with_macros(server),
        &["the macro plantuml needs a body (a puml code block makes it)"],
    );
    refused(
        "[macro tok] [macro toc: a=1, type=x] [macro tok: a=1] [macro toc: a=2]",
        plain,
        &[
            "server lab has no macro tok",
            "the macro toc has no parameter a (it has maxLevel, type)",
            "the macro toc does not take type=x (it takes list, flat)",
        ],
    );
}

/// The macro browser says nothing of a macro by its other name, and an old server may not have this action.
#[test]
fn a_macro_without_a_description_only_has_to_be_there() {
    let body = file("no-description", "[macro web-widget: a=b]\n");
    let none: [fn() -> Reply; 2] =
        [|| ok(json!({"details": null})), || status(404, json!({"message": "No such action"}))];
    for description in none {
        for (there, code) in [(macro_there as fn() -> Reply, 0), (macro_missing, 2)] {
            let server = attaching(move |path| match path {
                CONVERT => Some(there()),
                path => path.contains("macrobrowser").then(description),
            });
            let out = run("no-description", &lab(&server), &[&["write"], &PAGE[..], &[&body]].concat());
            let question =
                json!({"value": "<ac:structured-macro ac:name=\"web-widget\" />", "representation": "storage"});
            assert_eq!(sent_to(&server, &format!("POST {CONVERT}")), question);
            if code == 0 {
                done(&out);
                assert_eq!(changes(&server), [CONVERT, DRAFT]);
            } else {
                failed(&out, code, &["server lab has no macro web-widget"]);
                assert_eq!(changes(&server), [CONVERT]);
            }
        }
    }
}

#[test]
fn a_question_for_the_description_of_a_macro_that_fails_stops_the_write() {
    type Case = (fn() -> Reply, i32, &'static str);
    let body = file("description", "[macro toc]\n");
    let busy = || status(429, json!({"message": "Rate limit exceeded"})).header("Retry-After", "0");
    let cases: [Case; 4] = [
        (|| status(500, json!({"message": "Boom"})), 1, "500: Boom"),
        (refusal, 4, "403: No permission"),
        (|| status(401, json!({})), 3, "does not accept the token"),
        (busy, 5, "rate limit"),
    ];
    for (reply, code, reason) in cases {
        let server = attaching(move |path| path.contains("macrobrowser").then(reply));
        let out = run("description", &lab(&server), &[&["write"], &PAGE[..], &[&body]].concat());
        failed(&out, code, &["server lab", reason, "; nothing was sent"]);
        assert_eq!(changes(&server), [""; 0]);
    }
}

/// It has no such notation, so the brackets are text there.
#[test]
fn a_macro_in_a_text_for_jira_is_text() {
    let body = file("jira-macro", "[macro toc]\n");
    for args in [&ISSUE[..], &ISSUE_COMMENT] {
        let server = with_described_macros();
        done(&run("jira-macro", &lab(&server), &[&["write"], args, &[&body]].concat()));
        assert_eq!(asked_macros(&server), [""; 0]);
    }
}

const TEXTS: [&[&str]; 4] = [&PAGE, &PAGE_COMMENT, &ISSUE, &ISSUE_COMMENT];

/// As `attaching`, for a server that has the user `kim` and one with the name `Lee Min`.
fn with_users(reply: impl Fn() -> Reply + Send + 'static) -> Server {
    attaching(move |path| match path.split_once("/user?")? {
        (_, "username=kim") => {
            Some(ok(json!({"type": "known", "username": "kim", "name": "kim", "displayName": "Kim"})))
        }
        _ => Some(reply()),
    })
}

fn no_user() -> Reply {
    status(404, json!({"message": "No user", "errorMessages": ["The user named 'x' does not exist"], "errors": {}}))
}

/// The questions for users.
fn asked_users(server: &Server) -> Vec<String> {
    let lines = server.lines();
    lines
        .iter()
        .filter_map(|line| Some(line.split_once("/user")?.1.to_owned()))
        .filter(|line| line != "/current")
        .collect()
}

#[test]
fn a_mention_is_sent_once_the_server_knows_the_user() {
    let body = file("mention", "[~kim] and *[~kim]*, but not `[~lee]` or \\[~min].\n");
    for args in TEXTS {
        let server = with_users(no_user);
        let call = |grade| run("mention", &lab(&server), &[&[grade], args, &[&body, "--json"]].concat());
        let preview = json_of(&call("preview"));
        assert_eq!(server.lines(), [""; 0]);
        let text = preview["request"]["body"].to_string();
        let sent = if args[0] == "page" { "<ri:user ri:username=\\\"kim\\\" />" } else { "[~kim]" };
        assert_eq!(text.matches(sent).count(), 2, "{text}");
        done(&call("write"));
        assert_eq!(asked_users(&server), ["?username=kim"]);
        assert_eq!(changes(&server).len(), 1);
    }
}

/// The question of Confluence for the users that match `words`, which are in the form of a query.
fn search_for(words: &str) -> String {
    format!("/rest/api/search?cql=user.fullname+%7E+%22{words}%22&limit=10")
}

#[test]
fn a_mention_of_nobody_stops_the_write() {
    let body = drawn("nobody", "[~kim] and [~Lee Min]\n\n![a](그림.svg)\n");
    for args in TEXTS {
        let server = attaching(|path| {
            if path == search_for("Lee+Min") {
                let lee = json!({"type": "known", "username": "lee", "displayName": "Lee Min"});
                // Text from the server must not make a line of its own.
                let min = json!({"type": "known", "username": "min2", "displayName": "Min\nLee"});
                let found = [lee, min].map(|user| json!({"user": user, "entityType": "user"}));
                return Some(ok(json!({"results": found, "limit": 10, "totalSize": 2})));
            }
            match path.split_once("/user")?.1 {
                "?username=kim" => Some(ok(json!({"username": "kim", "name": "kim"}))),
                "/search?username=Lee+Min&maxResults=10" => Some(ok(
                    json!([{"name": "lee", "displayName": "Lee Min"}, {"name": "min2", "displayName": "Min\nLee"}]),
                )),
                "/current" => None,
                _ => Some(no_user()),
            }
        });
        let out = run("nobody", &lab(&server), &[&["write"], args, &[&body]].concat());
        let matching = "no user \"Lee Min\"; users that match: Lee Min (lee), Min Lee (min2); \\[~Lee Min]";
        failed(&out, 2, &[matching, "; nothing was sent\n"]);
        assert_eq!(changes(&server), [""; 0]);
    }
}

/// The refusal is the answer in any case. Those that match only help to mend the call.
#[test]
fn a_mention_of_nobody_is_refused_without_those_that_match() {
    let body = file("no-match", "[~lee]\n");
    let cases: [fn() -> Reply; 6] = [
        || ok(json!({"results": [], "limit": 10, "totalSize": 0})),
        || status(400, json!({"message": "No field exists with name: user.fullname"})),
        refusal,
        || status(500, json!({"message": "Boom"})),
        || ok(json!({"message": "Blocked"})),
        || status(0, json!(0)),
    ];
    for reply in cases {
        for args in &TEXTS[..2] {
            let server = attaching(move |path| match path {
                "/rest/api/user?username=lee" => Some(no_user()),
                path => (path == search_for("lee")).then(reply),
            });
            let out = run("no-match", &lab(&server), &[&["write"], *args, &[&body]].concat());
            let message = "server lab has no user \"lee\"; \\[~lee] mentions nobody and stays text; nothing was sent\n";
            failed(&out, 2, &[message]);
            assert!(server.lines().iter().any(|line| line.ends_with(&search_for("lee"))), "{:?}", server.lines());
            assert_eq!(changes(&server), [""; 0]);
        }
    }
}

/// A quote or a backslash could end the text in the query. The search does not look at signs.
#[test]
fn a_name_cannot_change_the_search() {
    for (name, shown, words) in [
        ("Lee' OR (type = page)", "Lee' OR (type = page)", "Lee%27+OR+%28type+%3D+page%29"),
        ("Lee\" OR type = page", "Lee\\\" OR type = page", "Lee++OR+type+%3D+page"),
        ("Lee\\\\", "Lee\\\\", "Lee+"),
    ] {
        let body = file("operators", format!("[~{name}]\n"));
        let server = with_users(no_user);
        let out = run("operators", &lab(&server), &[&["write"], &PAGE_COMMENT[..], &[&body]].concat());
        failed(&out, 2, &[&format!("has no user \"{shown}\"")]);
        let searches: Vec<_> = server.lines().into_iter().filter(|line| line.contains("/rest/api/search")).collect();
        assert_eq!(searches, [format!("GET {}", search_for(words))]);
    }
}

/// The display name can have signs that the user name cannot.
#[test]
fn a_name_that_no_mention_can_have_is_refused() {
    let body = file("signs", "Ask [~Kim [ACME]] first\n");
    for args in TEXTS {
        let server = attaching(|path| {
            let kim = json!({"type": "known", "username": "kim", "name": "kim", "displayName": "Kim [ACME]"});
            if path == search_for("Kim+%5BACME%5D") {
                return Some(ok(json!({"results": [{"user": kim}]})));
            }
            let is_search = path.contains("/user/search?username=Kim+%5BACME%5D");
            path.contains("/user?username=").then(no_user).or(is_search.then(|| ok(json!([kim]))))
        });
        let call = |grade| run("signs", &lab(&server), &[&[grade], args, &[&body]].concat());
        let preview = call("preview");
        done(&preview);
        says(&preview.stdout, &["simplified: mention Kim [ACME]"], &[]);
        assert_eq!(server.lines(), [""; 0]);
        let matching = "no user \"Kim [ACME]\"; users that match: Kim [ACME] (kim); \\[~Kim [ACME]]";
        failed(&call("write"), 2, &[matching, "; nothing was sent\n"]);
        assert_eq!(changes(&server), [""; 0]);
    }
}

#[test]
fn a_user_whose_name_no_mention_can_have_is_refused() {
    let body = file("sign-user", "Ask [~a*b] first\n");
    for args in TEXTS {
        let server = attaching(|path| {
            let found =
                json!({"type": "known", "username": "a*b", "name": "a*b", "userKey": "2c92", "displayName": "A"});
            path.contains("/user?username=a*b").then(|| ok(found))
        });
        let out = run("sign-user", &lab(&server), &[&["write"], args, &[&body]].concat());
        let end = if args[0] == "page" { "; [~userkey:2c92] does" } else { "" };
        let message = format!(
            "[~a*b] cannot mention the user \"a*b\", as the name has a sign that no mention can have{end}; nothing was sent\n"
        );
        failed(&out, 2, &[&message]);
        assert_eq!(changes(&server), [""; 0]);
    }
}

/// `read` gives a key where Confluence does not give the name of the user, so that is no reason to refuse it.
#[test]
fn a_mention_by_key_is_sent_as_it_was_read() {
    let body = file("by-key", "[~userkey:2c92]\n");
    let replies: [fn() -> Reply; 4] = [
        || ok(json!({"username": "kim", "userKey": "2c92"})),
        refusal,
        || status(500, json!({"message": "Boom"})),
        || ok(json!({"message": "Blocked"})),
    ];
    for reply in replies {
        for args in &TEXTS[..2] {
            let server = with_users(reply);
            let out = run("by-key", &lab(&server), &[&["write"], *args, &[&body]].concat());
            done(&out);
            assert_eq!(asked_users(&server), ["?key=2c92"]);
            let sent = sent_to(&server, "POST /rest/api/content")["body"].to_string();
            assert!(sent.contains("<ri:user ri:userkey=\\\"2c92\\\" />"), "{sent}");
        }
    }
}

/// Such as one from another server, or with a slip.
#[test]
fn a_key_of_nobody_stops_the_write() {
    let body = file("no-key", "[~userkey:2c92]\n");
    for args in &TEXTS[..2] {
        let server = with_users(no_user);
        let out = run("no-key", &lab(&server), &[&["write"], *args, &[&body]].concat());
        let message = "server lab has no user with the key \"2c92\"; \\[~userkey:2c92] mentions nobody and stays text; \
            nothing was sent\n";
        failed(&out, 2, &[message]);
        assert_eq!(asked_users(&server), ["?key=2c92"], "a search by name finds no key");
        assert_eq!(changes(&server), [""; 0]);
        done(&run("no-key", &lab(&server), &[&["preview"], *args, &[&body]].concat()));
        assert_eq!(asked_users(&server).len(), 1);
    }
}

#[test]
fn a_question_for_a_user_that_fails_stops_the_write() {
    type Case = (fn() -> Reply, i32, &'static str);
    let body = file("user-question", "[~lee]\n");
    let busy = || status(429, json!({"message": "Rate limit exceeded"})).header("Retry-After", "0");
    let cases: [Case; 4] = [
        (|| status(500, json!({"message": "Boom"})), 1, "500: Boom"),
        (refusal, 4, "403: No permission"),
        (|| ok(json!({"message": "Blocked"})), 1, "name\""),
        (busy, 5, "rate limit"),
    ];
    for (reply, code, reason) in cases {
        for args in TEXTS {
            let server = with_users(reply);
            let out = run("user-question", &lab(&server), &[&["write"], args, &[&body]].concat());
            failed(&out, code, &["server lab", reason, "; nothing was sent"]);
            says(&out.stderr, &[], &["may have", "no user"]);
            assert_eq!(changes(&server), [""; 0]);
        }
    }
}
