//! Runs `page restore` against servers of the test's own. The answers have the shape that Confluence 9.2 gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

const GRADES: [&str; 2] = ["preview", "write"];

/// The present body, with an image of atldc that `OLD` lacks.
const NOW: &str = "<p>Now <ac:image><ri:attachment ri:filename=\"flow-0123456789abcdef.svg\" /></ac:image></p>";
/// The body of version 3. Of its attachments the page still has `kept.png`.
const OLD: &str = "<ac:structured-macro ac:name=\"toc\" ac:macro-id=\"1-2\" /><p style=\"color: red;\">Old \
     <ac:image><ri:attachment ri:filename=\"Kept.png\" /></ac:image>\
     <ac:link><ri:attachment ri:filename=\"R&amp;D &uuml;.pdf\"/></ac:link>\
     <ac:image><ri:attachment ri:filename=\"other.png\"><ri:page ri:content-title=\"B\" /></ri:attachment></ac:image></p>";

fn version(number: u64, message: &str) -> Value {
    let by = json!({"type": "known", "username": "lee", "displayName": "Lee"});
    json!({"by": by, "when": "2026-12-20T01:00:00.000Z", "message": message, "number": number, "minorEdit": false})
}

fn content(id: &str, body: &str, number: u64, title: &str) -> Value {
    json!({
        "id": id, "type": if id == "5" { "blogpost" } else { "page" }, "title": title, "space": {"key": "DEV"},
        "status": if number >= 7 { "current" } else { "historical" }, "version": version(number, ""),
        "body": {"storage": {"value": body, "representation": "storage"}}
    })
}

/// The page 123 with the versions 3 and 7, which is the present one. Version 5 had the present body, and version 6 no
/// attachments.
fn answer(line: &str) -> Reply {
    let (path, query) = line.split_once('?').unwrap_or((line, ""));
    let old = |number: u64| query.starts_with(&format!("status=historical&version={number}&"));
    let attachment = |id: &str, name: &str| json!({"id": id, "type": "attachment", "title": name});
    match path {
        "GET /rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "GET /rest/api/content/123" if old(3) => ok(content("123", OLD, 3, "Old\nnotes")),
        "GET /rest/api/content/123" if old(5) => ok(content("123", NOW, 5, "Old notes")),
        "GET /rest/api/content/123" if old(6) => ok(content("123", "<p>Six</p>", 6, "Notes")),
        "GET /rest/api/content/5" if old(6) => ok(content("5", "<p>Six</p>", 6, "News")),
        "GET /rest/api/content/123" if !query.contains("historical") => ok(content("123", NOW, 7, "Notes")),
        "GET /rest/api/content/5" if !query.contains("historical") => ok(content("5", "<p>Post</p>", 7, "News")),
        "GET /rest/api/content/778" => ok(json!({"id": "778", "type": "comment", "title": "Re: Notes"})),
        "GET /rest/api/content/123/child/attachment" => {
            let all = [attachment("att1", "kept.png"), attachment("att2", "flow-0123456789abcdef.svg")];
            ok(json!({"results": all, "start": 0, "limit": 100, "size": 2, "_links": {}}))
        }
        "GET /rest/api/content/123/child/comment" => ok(json!({"results": [], "size": 0, "_links": {}})),
        "PUT /rest/api/content/123" => ok(content("123", OLD, 8, "Notes")),
        "PUT /rest/api/content/5" => ok(content("5", "<p>Six</p>", 8, "News")),
        _ => status(404, json!({"message": "No content found"})),
    }
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

fn hash(body: &str) -> String {
    let show = json!({"id": "1", "type": "page", "title": "T", "body": {"storage": {"value": body}}});
    let server = Server::start(move |_, _| ok(show.clone()));
    let out = run("hash", &lab(&server), &["read", "page", "show", "1"]);
    done(&out);
    out.stdout.split_once("Body hash: ").expect("hash").1[..16].to_owned()
}

fn restore(name: &str, server: &Server, grade: &str, args: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "page", "restore"], args].concat())
}

/// The requests that could change something, with their bodies.
fn changes(server: &Server) -> Vec<(String, Value)> {
    let requests = server.requests.lock().expect("requests");
    let changes = requests.iter().filter(|request| !request.line.starts_with("GET "));
    changes.map(|r| (r.line.clone(), serde_json::from_slice(&r.body).unwrap_or_default())).collect()
}

/// Checks what `args` show and send for `page`, whose present body is `now`.
#[track_caller]
fn check(page: &str, now: &str, args: &[&str], name: &str, lines: &str, put: Value) {
    let server = server();
    let hash = hash(now);
    let args = [&[page, "--body-hash", &hash], args].concat();
    let out = restore("restore", &server, "preview", &args);
    done(&out);
    let first = "Preview: nothing was changed. The same command with write sends this to server lab at";
    assert_eq!(out.stdout, format!("{first} {}/\n\nChange of {name}\n{lines}", server.url));
    assert_eq!(changes(&server), []);

    let out = restore("restore", &server, "write", &args);
    done(&out);
    let url = format!("{}/pages/viewpage.action?pageId={page}", server.url);
    assert_eq!(out.stdout, format!("Changed {name}\n{url} (server lab)\n{lines}"));
    assert_eq!(changes(&server), [(format!("PUT /rest/api/content/{page}"), put)]);
}

#[test]
fn the_body_of_an_old_version_comes_back() {
    let lines = "Body: version 7 -> version 3, 2026-12-20T01:00:00.000Z, Lee (lee)\n\
        Title: stays Notes; version 3 had the title Old notes\n\
        This body names, but the page does not have: R&D ü.pdf\n\
        no longer shown, but still attached: flow-0123456789abcdef.svg; delete-unused-images deletes such images\n";
    // With the present title, and the body as the server gave it.
    let body = |value: &str| json!({"storage": {"value": value, "representation": "storage"}});
    let put = json!({"type": "page", "title": "Notes", "version": {"number": 8}, "body": body(OLD)});
    check("123", NOW, &["--version", "3"], "page 123 Notes", lines, put);

    let lines = "Body: version 7 -> version 6, 2026-12-20T01:00:00.000Z, Lee (lee)\nNote: Back to\u{a0}six\n";
    let version = json!({"number": 8, "message": "Back to\u{a0}six"});
    let put = json!({"type": "blogpost", "title": "News", "version": version, "body": body("<p>Six</p>")});
    let args = ["--version", "6", "--note", "Back to\u{a0}six"];
    check("5", "<p>Post</p>", &args, "blogpost 5 News", lines, put);
}

#[test]
fn json_has_the_request_and_then_the_new_version() {
    let server = server();
    let hash = hash(NOW);
    let args = ["123", "--version", "3", "--body-hash", &hash, "--json"];
    let preview = json_of(&restore("json", &server, "preview", &args));
    let request = &preview["requests"][0];
    assert_eq!(request["method"], "PUT");
    assert_eq!(request["url"], format!("{}/rest/api/content/123", server.url));
    assert_eq!(request["body"]["body"]["storage"]["value"], OLD);
    let written = json_of(&restore("json", &server, "write", &args));
    assert_eq!(written["responses"][0]["version"]["number"], 8);
    assert_eq!(written["changed"].as_array().map(Vec::len), Some(4), "{written}");
}

#[test]
fn a_body_that_the_page_has_is_no_change() {
    let hash = hash(NOW);
    for (number, why) in [
        ("7", "whose present version is 7"),
        ("5", "which has the body of version 5 already; version 5 had the title Old notes"),
    ] {
        for grade in GRADES {
            let server = server();
            let out = restore("same", &server, grade, &["123", "--version", number, "--body-hash", &hash]);
            done(&out);
            let url = format!("{}/pages/viewpage.action?pageId=123", server.url);
            assert_eq!(out.stdout, format!("No change of page 123 Notes, {why}\n{url} (server lab)\n"));
            assert_eq!(changes(&server), []);
        }
    }
}

#[test]
fn what_was_not_read_is_not_replaced() {
    let (now, old) = (hash(NOW), hash(OLD));
    let cases: [(&[&str], i32, &[&str]); 5] = [
        (&["123", "--version", "3", "--body-hash", &old], 2, &["does not have the hash", "nothing was changed"]),
        // Also if there is nothing to do.
        (&["123", "--version", "7", "--body-hash", &old], 2, &["does not have the hash", "nothing was changed"]),
        (&["123", "--version", "9", "--body-hash", &now], 4, &["page 123 has no version 9", "read page history"]),
        (&["778", "--version", "3", "--body-hash", &now], 4, &["778 is no page"]),
        (&["99", "--version", "3", "--body-hash", &now], 4, &["No content found"]),
    ];
    for (args, code, words) in cases {
        for grade in GRADES {
            let server = server();
            failed(&restore("refused", &server, grade, args), code, words);
            assert_eq!(changes(&server), []);
        }
    }
    for args in [&["123", "--version", "3"][..], &["123", "--body-hash", &now], &["123", "--version", "0"]] {
        assert_eq!(restore("refused", &server(), "write", args).code, Some(2));
    }
}

#[test]
fn a_failure_says_what_was_done() {
    type Case = (fn() -> Reply, i32, &'static str);
    let hash = hash(NOW);
    let not_changed = "; not changed: Body: version 7 -> version 6";
    let cases: [Case; 4] = [
        (|| status(403, json!({"message": "No permission"})), 4, not_changed),
        (|| status(400, json!({"message": "Boom"})), 1, not_changed),
        // What was read is not the present version any more, and the new one stays.
        (
            || status(409, json!({"message": "Version"})),
            2,
            "; somebody else was faster; read it again; not changed: Body",
        ),
        (|| status(0, json!(0)), 1, "; this may have been changed all the same: Body: version 7 -> version 6"),
    ];
    for (reply, code, words) in cases {
        let server = Server::by_line(move |line, _| if line.starts_with("PUT ") { reply() } else { answer(line) });
        let args = ["123", "--version", "6", "--body-hash", &hash];
        failed(&restore("failure", &server, "write", &args), code, &[words]);
    }
}

/// What the output is to say cannot be known then.
#[test]
fn what_cannot_be_read_stops_it_before_the_change() {
    type Case = (&'static str, fn() -> Reply, i32, &'static str);
    let hash = hash(NOW);
    let cases: [Case; 4] = [
        ("GET /rest/api/content/123/child/attachment", || status(500, json!({"message": "Boom"})), 1, "500: Boom"),
        ("GET /rest/api/content/123/child/comment", refusal, 4, "403"),
        (
            "GET /rest/api/content/123?status=historical",
            || ok(content("123", "<p>a</b>", 3, "Notes")),
            2,
            "cannot read version 3 of page 123 Notes",
        ),
        // An empty body would take its place.
        (
            "GET /rest/api/content/123?status=historical",
            || ok(json!({"id": "123", "type": "page", "title": "Notes", "version": version(3, "")})),
            1,
            "the server gives no body for version 3 of page 123 Notes; nothing was changed",
        ),
    ];
    for (asked, reply, code, words) in cases {
        for grade in GRADES {
            let server = Server::by_line(move |line, _| if line.starts_with(asked) { reply() } else { answer(line) });
            let args = ["123", "--version", "3", "--body-hash", &hash];
            failed(&restore("stopped", &server, grade, &args), code, &[words]);
            assert_eq!(changes(&server), []);
        }
    }
}

fn refusal() -> Reply {
    status(403, json!({"message": "No permission"}))
}
