//! Runs `preview` and `write` against servers of the test's own. The answers have the shape that Jira 9.12 and
//! Confluence 9.2 give.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;

use serde_json::{Value, json};

use common::{Reply, Server, TOKEN, done, failed, lab, ok, run, run_with, status};

const UNSURE: &str = "may have been created";
const PAGE: [&str; 7] = ["page", "create", "--space", "DEV", "--title", "Notes", "--body-file"];
const PAGE_COMMENT: [&str; 4] = ["page", "comment", "123", "--body-file"];
const ISSUE: [&str; 9] =
    ["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails", "--body-file"];
const ISSUE_COMMENT: [&str; 4] = ["issue", "comment", "PROJ-1", "--body-file"];

/// A file for --body-file. `name` must be unique per test.
fn file(name: &str, content: impl AsRef<[u8]>) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("write-{name}.md"));
    fs::write(&path, content).expect("body file");
    path.to_str().expect("path").to_owned()
}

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
    serde_json::from_str(&post.body).expect("JSON")
}

fn json_of(out: &common::Out) -> Value {
    done(out);
    serde_json::from_str(&out.stdout).expect("JSON")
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
        let response: Value = serde_json::from_str(&answer.body).expect("JSON");
        let server = answering(move || status(answer.status, serde_json::from_str(&answer.body).expect("JSON")));
        let call = |grade| json_of(&run("same", &lab(&server), &[&[grade], args, &[body, "--json"]].concat()));

        let preview = call("preview");
        assert_eq!(server.lines(), [""; 0]);
        let written = call("write");
        let url = format!("{}{path}", server.url);
        let request = json!({"method": "POST", "url": url, "body": sent(&server)});
        assert_eq!(preview, json!({"server": "lab", "request": request, "simplified": simplified}));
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
    for reply in [anonymous, || status(401, json!({}))] {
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
    failed(&out, 1, &["server lab answered 400: issuetype: The issue type selected is invalid."]);
}

#[test]
fn a_server_that_is_not_there_has_created_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let config = format!("[servers.lab]\nconfluence = \"http://{}\"\n", listener.local_addr().expect("address"));
    let body = file("down", "Done in build 7");
    let write = || run("down", &config, &[&["write"], &PAGE_COMMENT[..], &[&body]].concat());
    // Goes away between the question who the user is and the POST.
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("connection");
        drop(listener);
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
