//! Runs `page copy` against servers of the test's own. The answers have the shape that Confluence 9.2 gives.

mod common;

use std::cell::Cell;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

const GRADES: [&str; 2] = ["preview", "write"];

/// Has what Markdown cannot hold, the mark of an inline comment, and a link that names no space.
const STORED: &str = "<ac:structured-macro ac:name=\"info\" ac:macro-id=\"1-2\"><ac:rich-text-body><p>a&nbsp;b</p>\
     </ac:rich-text-body></ac:structured-macro><p style=\"color: red;\">\
     <ac:inline-comment-marker ac:ref=\"r\">글</ac:inline-comment-marker> \
     <ac:link><ri:page ri:content-title=\"Home\" /></ac:link></p>";

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\xff";
const DIAGRAM: &[u8] = b"<mxfile/>";
/// What is attached to the page 123, with the type and the content, the newest first as the server gives them.
const FILES: [(&str, &str, &[u8]); 3] = [
    ("그림 1.png", "image/png", PNG),
    // An app finds its diagram by the type, as the name has no ending.
    ("Flow", "application/vnd.jgraph.mxfile", DIAGRAM),
    ("empty.txt", "text/plain\r\nX: 1", b""),
];

/// Who can view the page by a restriction of its own.
fn limits(id: &str) -> Value {
    let (users, groups) = match id {
        "124" => (json!([{"username": "kim", "displayName": "Kim"}]), json!([{"type": "group", "name": "hr"}])),
        "30" => (json!([{"username": "lee", "displayName": "Lee"}]), json!([])),
        _ => (json!([]), json!([])),
    };
    json!({"read": {"restrictions": {"user": {"results": users}, "group": {"results": groups}}}})
}

fn page(id: &str) -> Option<Value> {
    let above = |id: &str, title: &str| json!({"id": id, "type": "page", "title": title, "restrictions": limits(id)});
    let parent = |id: &str, title: &str| json!([above(id, title)]);
    let (kind, space, title, above) = match id {
        "10" => ("page", "DEV", "Home", json!([])),
        "12" => ("page", "DEV", "Archive", parent("10", "Home")),
        "20" => ("page", "OPS", "Team", json!([])),
        "123" => ("page", "DEV", "Notes", parent("10", "Home")),
        "124" => ("page", "DEV", "Secret", parent("10", "Home")),
        "30" => ("page", "DEV", "Staff", parent("10", "Home")),
        "31" => ("page", "DEV", "Plan", json!([above("10", "Home"), above("30", "Staff")])),
        "32" => ("page", "DEV", "Plans", json!([above("10", "Home"), above("30", "Staff")])),
        "5" => ("blogpost", "DEV", "News", json!([])),
        "778" => ("comment", "DEV", "Re: Notes", json!([])),
        _ => return None,
    };
    let label = |prefix: &str, name: &str| json!({"prefix": prefix, "name": name, "id": "1"});
    let labels = if id == "123" {
        vec![label("global", "template"), label("my", "fav"), label("global", "주간")]
    } else {
        vec![]
    };
    Some(json!({
        "id": id, "type": kind, "status": "current", "title": title, "space": {"key": space, "name": "S"}, "ancestors": above,
        "version": {"number": 7, "when": "2026-12-25T02:59:51.436Z", "by": {"username": "kim", "displayName": "Kim"}},
        "metadata": {"labels": {"results": labels, "start": 0, "limit": 200, "size": labels.len()}},
        "restrictions": limits(id),
        "body": {"storage": {"value": STORED, "representation": "storage"}}
    }))
}

fn attachment(name: &str, kind: &str, size: usize) -> Value {
    json!({
        "id": "900", "type": "attachment", "title": name, "version": {"number": 1},
        "extensions": {"mediaType": kind, "fileSize": size, "comment": ""}
    })
}

fn made(id: &str) -> Value {
    let links = json!({"base": "https://wiki.lab.example.com", "webui": format!("/spaces/DEV/pages/{id}/New")});
    json!({"id": id, "type": "page", "status": "current", "title": "New", "_links": links})
}

fn answer(line: &str) -> Reply {
    let (path, query) = line.split_once('?').unwrap_or((line, ""));
    let missing = || status(404, json!({"message": "No content found"}));
    match path {
        "GET /rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "GET /rest/api/content" if query.starts_with("spaceKey=NONE&") => {
            status(404, json!({"message": "No space with key : NONE"}))
        }
        "GET /rest/api/content" => {
            let found = if query == "spaceKey=DEV&title=archive" { page("12") } else { None };
            ok(json!({"results": found.into_iter().collect::<Vec<_>>()}))
        }
        "GET /rest/api/content/123/child/attachment" => {
            // The server gives them in parts.
            let start = usize::from(query.ends_with("start=2")) * 2;
            let part = FILES[start..].iter().take(2).map(|(name, kind, content)| attachment(name, kind, content.len()));
            let next = if start == 0 { json!({"next": "/rest"}) } else { json!({}) };
            ok(json!({"results": part.collect::<Vec<_>>(), "start": start, "limit": 2, "_links": next}))
        }
        "GET /rest/api/content/124/child/attachment"
        | "GET /rest/api/content/30/child/attachment"
        | "GET /rest/api/content/31/child/attachment" => ok(json!({"results": [], "_links": {}})),
        "GET /download/attachments/123/%EA%B7%B8%EB%A6%BC%201.png" => bytes(PNG),
        "GET /download/attachments/123/Flow" => bytes(DIAGRAM),
        "GET /download/attachments/123/empty.txt" => bytes(b""),
        "POST /rest/api/content" => {
            ok(json!({"id": "456", "status": "draft", "title": "New", "_links": made("456")["_links"]}))
        }
        "POST /rest/api/content/456/child/attachment" => ok(json!({"results": [], "size": 1})),
        "PUT /rest/api/content/456" => ok(made("456")),
        "POST /rest/api/content/456/label" => ok(json!({"results": [], "size": 2})),
        _ => match path.strip_prefix("GET /rest/api/content/") {
            Some(id) => page(id).map_or_else(missing, ok),
            None => missing(),
        },
    }
}

fn bytes(content: &[u8]) -> Reply {
    Reply { body: content.to_vec(), ..ok(Value::Null) }
}

/// Answers as `answer`, but the request number `nth` that starts with `failing` with `reply`.
fn server_but(failing: &'static str, nth: usize, reply: fn() -> Reply) -> Server {
    let count = Cell::new(0);
    Server::by_line(move |line, _| {
        let is_failing = line.starts_with(failing);
        count.set(count.get() + usize::from(is_failing));
        if is_failing && count.get() == nth { reply() } else { answer(line) }
    })
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

fn call(name: &str, server: &Server, grade: &str, args: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "page", "copy"], args].concat())
}

/// The requests that change something.
fn changes(server: &Server) -> Vec<String> {
    server.lines().into_iter().filter(|line| !line.starts_with("GET ")).collect()
}

#[track_caller]
fn sent(server: &Server, line: &str) -> Value {
    let requests = server.requests.lock().expect("requests");
    serde_json::from_slice(&requests.iter().find(|request| request.line == line).expect(line).body).expect("JSON")
}

/// Checks that `args` are refused, with these words, before anything is made.
#[track_caller]
fn refused(test: &str, server: impl Fn() -> Server, args: &[&str], code: i32, words: &[&str]) {
    for grade in GRADES {
        let server = server();
        failed(&call(test, &server, grade, args), code, words);
        assert_eq!(changes(&server), [""; 0]);
    }
}

const COPY: [&str; 3] = ["123", "--title", "New"];

#[test]
fn a_preview_shows_what_the_new_page_gets_and_what_not() {
    let server = server();
    let out = call("preview", &server, "preview", &COPY);
    done(&out);
    let expected = format!(
        "Preview: nothing was sent. The same command with write sends this to server lab at {}/

New page
Space: DEV
Title: New
Parent: 10 Home
Copy of: page 123 Notes, version 7
Attachments: empty.txt (0 bytes), Flow (9 bytes), 그림 1.png (10 bytes)
Labels: template, 주간
Not copied: comments, restrictions and earlier versions
Body: as it is, {} bytes of Confluence storage format
",
        server.url,
        STORED.len()
    );
    assert_eq!(out.stdout, expected);
    assert_eq!(changes(&server), [""; 0]);
}

#[test]
fn a_copy_has_the_body_the_files_and_the_labels() {
    let server = server();
    let out = call("copy", &server, "write", &COPY);
    done(&out);
    let expected = "Created page 456 New
https://wiki.lab.example.com/spaces/DEV/pages/456/New (server lab)
attached: empty.txt, Flow, 그림 1.png
labels: template, 주간
not copied: comments, restrictions and earlier versions
";
    assert_eq!(out.stdout, expected);
    let attach = "POST /rest/api/content/456/child/attachment?status=draft";
    let [draft, publish, label] =
        ["POST /rest/api/content", "PUT /rest/api/content/456?status=draft", "POST /rest/api/content/456/label"];
    assert_eq!(changes(&server), [draft, attach, attach, attach, publish, label]);
    let body = json!({"storage": {"value": STORED, "representation": "storage"}});
    let expected = json!({
        "type": "page", "title": "New", "space": {"key": "DEV"}, "ancestors": [{"id": "10"}], "body": body,
        "status": "draft"
    });
    assert_eq!(sent(&server, draft), expected);
    assert_eq!(sent(&server, publish)["body"], body);
    let labels = json!([{"prefix": "global", "name": "template"}, {"prefix": "global", "name": "주간"}]);
    assert_eq!(sent(&server, label), labels);

    let requests = server.requests.lock().expect("requests");
    let files = requests.iter().filter(|request| request.line == attach);
    // The type of the first one would add a line to the request.
    let kinds = ["application/octet-stream", "application/vnd.jgraph.mxfile", "image/png"];
    for ((file, (name, _, content)), kind) in files.zip(FILES.into_iter().rev()).zip(kinds) {
        let head = format!("filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n");
        let part = [head.as_bytes(), content, b"\r\n--"].concat();
        assert!(file.body.windows(part.len()).any(|bytes| bytes == part), "{name}");
    }
}

#[test]
fn a_page_without_files_and_labels_needs_one_request() {
    let server = server();
    let out = call("plain", &server, "write", &["12", "--title", "New", "--parent", "12"]);
    failed(&out, 4, &["No content found"]);

    let server = self::server();
    let out = call("plain", &server, "write", &["124", "--title", "New", "--parent", "124"]);
    done(&out);
    let expected = "Created page 456 New
https://wiki.lab.example.com/spaces/DEV/pages/456/New (server lab)
not copied: comments, restrictions and earlier versions
";
    assert_eq!(out.stdout, expected);
    assert_eq!(changes(&server), ["POST /rest/api/content"]);
    let post = sent(&server, "POST /rest/api/content");
    assert_eq!((&post["ancestors"], &post["status"]), (&json!([{"id": "124"}]), &Value::Null));

    let out = call("plain", &server, "preview", &["124", "--title", "New", "--parent", "124"]);
    done(&out);
    let words = "Attachments: -\nLabels: -\nNot copied: comments, restrictions and earlier versions\nBody: ";
    assert!(out.stdout.contains(words), "{}", out.stdout);
}

const SECRET: &str = "only Kim (kim), group hr can view page 124 Secret; a copy at this place has no such restriction";
const STAFF: &str = "only Lee (lee) can view page 30 Staff; a copy at this place has no such restriction";

#[test]
fn a_page_that_not_all_can_view_is_not_copied_unasked_to_where_more_can() {
    for (id, place, lost) in [
        ("124", &[][..], SECRET),
        ("124", &["--parent", "12"], SECRET),
        ("124", &["--space", "OPS"], SECRET),
        // From a page above it.
        ("31", &["--parent", "12"], STAFF),
        ("31", &["--parent", "20"], STAFF),
        ("31", &["--space", "OPS"], STAFF),
        // Another restriction, which can let in others.
        ("124", &["--parent", "32"], SECRET),
        ("31", &["--parent", "124"], STAFF),
    ] {
        let args = [&[id, "--title", "New"], place].concat();
        refused("limits", server, &args, 2, &[lost, "nothing was sent; --allow-loss copies the page all the same"]);

        let args = [&args[..], &["--allow-loss"]].concat();
        let server = server();
        let left = format!("ot copied: comments, restrictions and earlier versions; {lost}\n");
        let out = call("limits", &server, "preview", &args);
        done(&out);
        assert!(out.stdout.contains(&format!("\nN{left}")), "{args:?}: {}", out.stdout);
        assert_eq!(changes(&server), [""; 0]);
        let out = call("limits", &server, "write", &args);
        done(&out);
        assert!(out.stdout.contains(&format!("\nn{left}")), "{args:?}: {}", out.stdout);
    }
}

#[test]
fn a_restriction_that_still_holds_needs_no_leave() {
    for args in [
        &["31", "--title", "New"][..],
        &["31", "--title", "New", "--parent", "30"],
        &["31", "--title", "New", "--parent", "32"],
        &["31", "--title", "New", "--parent", "31", "--allow-loss"],
        &["30", "--title", "New", "--parent", "31"],
    ] {
        let server = server();
        let out = call("holds", &server, "write", args);
        done(&out);
        let end = "\nnot copied: comments, restrictions and earlier versions\n";
        assert!(out.stdout.ends_with(end), "{args:?}: {}", out.stdout);
    }
}

#[test]
fn a_server_that_does_not_say_who_can_view_a_page_counts_as_restricted() {
    let silent = |without: fn(&mut Value)| {
        move || {
            Server::by_line(move |line, _| match line.starts_with("GET /rest/api/content/123?") {
                true => {
                    let mut found = page("123").expect("page");
                    without(&mut found);
                    ok(found)
                }
                false => answer(line),
            })
        }
    };
    let words = |page: &str| format!("the server does not say who can view page {page}; a copy at this place");
    let own = silent(|page| page["restrictions"] = Value::Null);
    refused("silent", own, &COPY, 2, &[&words("123 Notes"), "--allow-loss"]);
    let above = silent(|page| page["ancestors"][0]["restrictions"]["read"]["restrictions"]["group"] = json!({}));
    refused("silent", above, &[&COPY[..], &["--space", "OPS"]].concat(), 2, &[&words("10 Home"), "--allow-loss"]);
}

#[test]
fn a_copy_goes_where_the_options_say() {
    for (options, space, parent, ancestors) in [
        (&["--parent", "12"][..], "DEV", "12 Archive", json!([{"id": "12"}])),
        (&["--space", "DEV"], "DEV", "10 Home", json!([{"id": "10"}])),
        (&["--space", "DEV", "--parent", "123"], "DEV", "123 Notes", json!([{"id": "123"}])),
        (&["--space", "OPS"], "OPS", "-", Value::Null),
        (&["--parent", "20"], "OPS", "20 Team", json!([{"id": "20"}])),
        (&["--space", "OPS", "--parent", "20"], "OPS", "20 Team", json!([{"id": "20"}])),
    ] {
        let server = server();
        let args = [&COPY[..], options].concat();
        let out = call("place", &server, "preview", &args);
        done(&out);
        let place =
            format!("New page\nSpace: {space}\nTitle: New\nParent: {parent}\nCopy of: page 123 Notes, version 7\n");
        assert!(out.stdout.contains(&place), "{options:?}: {}", out.stdout);
        done(&call("place", &server, "write", &args));
        let post = sent(&server, "POST /rest/api/content");
        assert_eq!((&post["space"]["key"], &post["ancestors"]), (&json!(space), &ancestors), "{options:?}");
    }
}

#[test]
fn a_copy_of_the_first_page_of_a_space_has_no_parent() {
    let server = Server::by_line(|line, _| match line {
        "GET /rest/api/content/10/child/attachment?limit=100&expand=version&start=0" => {
            ok(json!({"results": [], "_links": {}}))
        }
        line => answer(line),
    });
    done(&call("first", &server, "write", &["10", "--title", "New"]));
    assert_eq!(sent(&server, "POST /rest/api/content")["ancestors"], Value::Null);
}

#[test]
fn a_link_keeps_its_page_in_another_space() {
    let server = server();
    let args = [&COPY[..], &["--space", "OPS"]].concat();
    let note = "inks that named no space and now name DEV: 1\n";
    let out = call("space", &server, "preview", &args);
    done(&out);
    let size = STORED.len() + " ri:space-key=\"DEV\"".len();
    let body = format!("Body: as it is but for these links, {size} bytes of Confluence storage format\n");
    for words in [&format!("\nL{note}"), &body] {
        assert!(out.stdout.contains(words), "{}", out.stdout);
    }
    assert_eq!(json_of(&call("space", &server, "preview", &[&args[..], &["--json"]].concat()))["changed_links"], 1);
    let out = call("space", &server, "write", &args);
    done(&out);
    assert!(out.stdout.contains(&format!("\nl{note}")), "{}", out.stdout);
    let expected = STORED.replace("<ri:page ", "<ri:page ri:space-key=\"DEV\" ");
    for line in ["POST /rest/api/content", "PUT /rest/api/content/456?status=draft"] {
        assert_eq!(sent(&server, line)["body"]["storage"]["value"], expected);
    }
}

#[test]
fn what_cannot_be_copied_or_placed_is_refused() {
    for (args, code, words) in [
        (&["5", "--title", "New"][..], 2, &["blogpost 5 News has no place in the tree of pages"][..]),
        (&["778", "--title", "New"], 4, &["778 is no page; its type is comment"]),
        (&["999", "--title", "New"], 4, &["No content found"]),
        (&["Notes", "--title", "New"], 2, &["page id"]),
        (&["123", "--title", " "], 2, &["the new title is empty"]),
        (&["123", "--title", "archive"], 2, &["space DEV has a page \"archive\" already, with the id 12"]),
        (&["123", "--title", "New", "--space", "NONE"], 4, &["No space with key : NONE"]),
        (&["123", "--title", "New", "--parent", "5"], 2, &["blogpost 5 News has no place in the tree of pages"]),
        (&["123", "--title", "New", "--parent", "778"], 4, &["778 is no page; its type is comment"]),
        (&["123", "--title", "New", "--space", "DEV", "--parent", "20"], 2, &["20 is in space OPS", "space DEV"]),
        (&["123", "--title", "New", "--space", "OPS", "--parent", "10"], 2, &["10 is in space DEV", "space OPS"]),
    ] {
        refused("refused", server, args, code, words);
    }
}

#[test]
fn a_file_that_cannot_be_copied_stops_all() {
    let one = |name: &'static str, size: usize| {
        move || {
            Server::by_line(move |line, _| match line {
                line if line.contains("/child/attachment?") => {
                    ok(json!({"results": [attachment(name, "text/plain", size)], "_links": {}}))
                }
                line => answer(line),
            })
        }
    };
    let nothing = "nothing was sent";
    let is_short = || server_but("GET /download/attachments/123/Flow", 1, || bytes(b"<html>"));
    let words = ["6 bytes instead of the 9 bytes", "the attachment Flow cannot be copied", nothing];
    refused("file", is_short, &COPY, 1, &words);
    let is_gone = || server_but("GET /download/attachments/123/Flow", 1, || status(404, json!({})));
    refused("file", is_gone, &COPY, 4, &["404", "the attachment Flow cannot be copied", nothing]);
    for name in ["a\";b.txt", " a.txt", "a\nb.txt", "a/b.txt", ""] {
        let words = ["the server may change the name of the attachment", "pageId=123", nothing];
        refused("file", one(name, 1), &COPY, 2, &words);
    }
    let words = ["268435457 bytes", "at most 268435456", "a browser can copy", "pageId=123", nothing];
    refused("file", one("a.iso", 268_435_457), &COPY, 2, &words);
}

#[test]
fn json_has_the_request_and_the_answer() {
    let server = server();
    let args = [&COPY[..], &["--json"]].concat();
    let shown = json_of(&call("json", &server, "preview", &args));
    let files = json!([
        {"name": "empty.txt", "bytes": 0}, {"name": "Flow", "bytes": 9}, {"name": "그림 1.png", "bytes": 10}
    ]);
    let url = format!("{}/rest/api/content", server.url);
    assert_eq!((&shown["server"], &shown["request"]["url"]), (&json!("lab"), &json!(url)));
    assert_eq!(shown["request"]["body"]["body"]["storage"]["value"], STORED);
    assert_eq!((&shown["attachments"], &shown["labels"]), (&files, &json!(["template", "주간"])));
    assert_eq!(shown["not_copied"], "comments, restrictions and earlier versions");
    assert_eq!(shown["changed_links"], 0);
    assert_eq!(changes(&server), [""; 0]);
    let written = json_of(&call("json", &server, "write", &args));
    assert_eq!((&written["server"], &written["response"]["id"]), (&json!("lab"), &json!("456")));
    assert_eq!((&written["attachments"], &written["labels"]), (&files, &json!(["template", "주간"])));
}

#[test]
fn a_failure_says_what_is_there() {
    let forbidden = || status(403, json!({"message": "No permission"}));
    let cut_off = || status(0, Value::Null);
    let failed_at = |failing, nth, reply, code, words: &[&str], not: &[&str]| {
        let server = server_but(failing, nth, reply);
        let out = call("failure", &server, "write", &COPY);
        failed(&out, code, words);
        for word in not {
            assert!(!out.stderr.contains(word), "{word:?} is in stderr: {}", out.stderr);
        }
        assert!(changes(&server).last().is_some_and(|line| line.starts_with(failing)), "{:?}", changes(&server));
    };
    let unlabelled = "labels not added: template, 주간";
    let attach = "POST /rest/api/content/456/child/attachment";
    failed_at(
        attach,
        2,
        forbidden,
        4,
        &["not attached: Flow, 그림 1.png", "not published", "draft 456", unlabelled],
        &[],
    );
    failed_at("PUT ", 1, forbidden, 4, &["No permission", "not published", "draft 456", unlabelled], &["not attached"]);
    failed_at("PUT ", 1, cut_off, 1, &["page 456 may have been published", unlabelled], &["not attached"]);
    let label = "POST /rest/api/content/456/label";
    let created = "page 456 was created, so do not create it again";
    failed_at(label, 1, forbidden, 4, &["No permission", created, unlabelled], &["may have", "draft"]);
    failed_at(label, 1, cut_off, 1, &[created, "may have got its labels all the same: template, 주간"], &["draft"]);
}
