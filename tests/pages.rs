//! Runs the commands that change a page but not its body, against servers of the test's own. The answers have the shape
//! that Confluence 7.19 and 9.2 give.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

const GRADES: [&str; 2] = ["preview", "write"];

/// Each page with its space, its title and the pages above it.
const PAGES: [(&str, &str, &str, &[&str]); 7] = [
    ("10", "DEV", "Home", &[]),
    ("12", "DEV", "Archive", &["10"]),
    ("123", "DEV", "Notes", &["10"]),
    ("124", "DEV", "Details", &["10", "123"]),
    ("20", "OPS", "Team", &[]),
    ("30", "DEV", "Index", &[]),
    ("5", "DEV", "News", &[]),
];

fn content(id: &str) -> Option<Value> {
    let (_, space, title, above) = PAGES.iter().find(|(known, ..)| *known == id)?;
    let above = above.iter().filter_map(|id| PAGES.iter().find(|(known, ..)| known == id));
    let above: Vec<_> = above.map(|(id, _, title, _)| json!({"id": id, "type": "page", "title": title})).collect();
    let by = json!({"username": "kim", "displayName": "Kim"});
    Some(json!({
        "id": id, "type": if id == "5" { "blogpost" } else { "page" }, "status": "current", "title": title,
        "space": {"key": space, "name": "Development"}, "ancestors": above,
        "version": {"number": 7, "when": "2026-12-25T02:59:51.436Z", "by": by},
        "body": {"storage": {"value": "<p>Old</p>", "representation": "storage"}}
    }))
}

fn answer(line: &str) -> Reply {
    let missing = || status(404, json!({"message": "No content found"}));
    let (path, query) = line.split_once('?').unwrap_or((line, ""));
    match path {
        "GET /rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "GET /rest/api/content/778" => ok(json!({"id": "778", "type": "comment", "title": "Re: Notes"})),
        // A title is found in capitals or not.
        "GET /rest/api/content" => {
            let is_asked = |title: &str| query.to_lowercase().contains(&format!("&title={}", title.to_lowercase()));
            let found = PAGES.iter().filter(|(_, space, title, _)| {
                query.starts_with(&format!("spaceKey={space}&")) && is_asked(title) && *title != "News"
            });
            ok(json!({"results": found.filter_map(|(id, ..)| content(id)).collect::<Vec<_>>(), "size": 1}))
        }
        _ => match path.split_once("/rest/api/content/") {
            Some(("GET " | "PUT ", id)) => content(id).map_or_else(missing, ok),
            _ => missing(),
        },
    }
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

/// As `server`, but answers the requests that start with `failing` with `reply`.
fn server_but(failing: &'static str, reply: fn() -> Reply) -> Server {
    Server::by_line(move |line, _| if line.starts_with(failing) { reply() } else { answer(line) })
}

fn call(name: &str, server: &Server, grade: &str, args: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "page"], args].concat())
}

/// The requests that could change something, with their bodies.
fn changes(server: &Server) -> Vec<(String, Value)> {
    let requests = server.requests.lock().expect("requests");
    let changes = requests.iter().filter(|request| !request.line.starts_with("GET "));
    changes.map(|r| (r.line.clone(), serde_json::from_slice(&r.body).unwrap_or_default())).collect()
}

/// Checks what `args` show and send: `name` is what they change, and `lines` how.
#[track_caller]
fn check(test: &str, args: &[&str], name: &str, id: &str, lines: &str, expected: &[(&str, Value)]) {
    let server = server();
    let out = call(test, &server, "preview", args);
    done(&out);
    let first = "Preview: nothing was changed. The same command with write sends this to server lab at";
    assert_eq!(out.stdout, format!("{first} {}/\n\nChange of {name}\n{lines}", server.url));
    assert_eq!(changes(&server), []);

    let out = call(test, &server, "write", args);
    done(&out);
    let url = format!("{}/pages/viewpage.action?pageId={id}", server.url);
    assert_eq!(out.stdout, format!("Changed {name}\n{url} (server lab)\n{lines}"));
    let expected: Vec<_> = expected.iter().map(|(line, body)| ((*line).to_owned(), body.clone())).collect();
    assert_eq!(changes(&server), expected);
}

/// Checks that `args` are refused, with these words, before a change is sent.
#[track_caller]
fn refused(test: &str, args: &[&str], code: i32, words: &[&str]) {
    for grade in GRADES {
        let server = server();
        failed(&call(test, &server, grade, args), code, words);
        assert_eq!(changes(&server), []);
    }
}

#[test]
fn a_page_gets_another_title_and_keeps_the_rest() {
    let put = |title: &str| json!({"type": "page", "title": title, "version": {"number": 8}});
    let line = "PUT /rest/api/content/123";
    let rename = |title| ["rename", "123", "--title", title];
    check(
        "rename",
        &rename("New | notes"),
        "page 123 Notes",
        "123",
        "Title: Notes -> New | notes\n",
        &[(line, put("New | notes"))],
    );
    // The server finds the page itself by this title.
    check("rename", &rename("NOTES"), "page 123 Notes", "123", "Title: Notes -> NOTES\n", &[(line, put("NOTES"))]);
}

#[test]
fn a_blog_post_can_have_the_title_of_a_page() {
    let put = json!({"type": "blogpost", "title": "Notes", "version": {"number": 8}});
    let args = ["rename", "5", "--title", "Notes"];
    check("rename-blog", &args, "blogpost 5 News", "5", "Title: News -> Notes\n", &[("PUT /rest/api/content/5", put)]);
}

#[test]
fn a_title_that_cannot_be_is_refused() {
    refused("title", &["rename", "123", "--title", "archive"], 2, &["space DEV", "\"archive\"", "id 12"]);
    refused("title", &["rename", "123", "--title", " "], 2, &["title", "empty"]);
    refused("title", &["rename", "778", "--title", "x"], 4, &["778 is no page; its type is comment"]);
    refused("title", &["rename", "999", "--title", "x"], 4, &["No content found"]);
}

#[test]
fn a_page_moves_below_another() {
    let put = |id: &str, title: &str, parent: &str| {
        let body = json!({"type": "page", "title": title, "version": {"number": 8}, "ancestors": [{"id": parent}]});
        (format!("PUT /rest/api/content/{id}"), body)
    };
    for (id, title, parent, line) in [
        ("123", "Notes", "12", "Parent: 10 Home -> 12 Archive (the pages below move along)\n"),
        ("124", "Details", "10", "Parent: 123 Notes -> 10 Home (the pages below move along)\n"),
        ("10", "Home", "30", "Parent: - -> 30 Index (the pages below move along)\n"),
    ] {
        let (put, body) = put(id, title, parent);
        let args = ["move", id, "--parent", parent];
        check("move", &args, &format!("page {id} {title}"), id, line, &[(&put, body)]);
    }
}

#[test]
fn a_place_that_a_page_cannot_have_is_refused() {
    let move_to = |id, parent| ["move", id, "--parent", parent];
    for (id, parent, code, words) in [
        ("123", "123", 2, &["page 123 Notes cannot be below itself"][..]),
        ("123", "124", 2, &["page 124 Details is below page 123 Notes"]),
        ("10", "124", 2, &["page 124 Details is below page 10 Home"]),
        ("123", "20", 2, &["20 is in space OPS", "a page in space DEV cannot be below it"]),
        ("5", "10", 2, &["blogpost 5 News", "no place"]),
        ("123", "5", 2, &["blogpost 5 News", "no place"]),
        ("123", "778", 4, &["778 is no page; its type is comment"]),
        ("123", "999", 4, &["No content found"]),
        ("123", "Home", 2, &["page id"]),
    ] {
        refused("place", &move_to(id, parent), code, words);
    }
}

#[test]
fn json_has_the_requests_and_the_answers() {
    let server = server();
    let args = ["rename", "123", "--title", "New", "--json"];
    let body = json!({"type": "page", "title": "New", "version": {"number": 8}});
    let url = format!("{}/rest/api/content/123", server.url);
    let expected = json!({"server": "lab", "requests": [{"method": "PUT", "url": url, "body": body}]});
    assert_eq!(json_of(&call("json", &server, "preview", &args)), expected);
    let written = json_of(&call("json", &server, "write", &args));
    assert_eq!(written["changed"], json!(["Title: Notes -> New"]));
    assert_eq!(written["responses"][0]["id"], "123");
}

#[test]
fn a_change_that_did_not_work_says_what_is_there() {
    let args = ["rename", "123", "--title", "New"];
    let message = "Version must be incremented on update. Current version is: 8.";
    let faster = server_but("PUT ", || {
        status(409, json!({"message": "Version must be incremented on update. Current version is: 8."}))
    });
    let words = ["409", message, "somebody else was faster", "read it again", "not changed: Title: Notes -> New"];
    failed(&call("unsure", &faster, "write", &args), 2, &words);
    let cut_off = server_but("PUT ", || status(0, Value::Null));
    failed(&call("unsure", &cut_off, "write", &args), 1, &["may have been changed all the same: Title: Notes -> New"]);
    let forbidden = server_but("PUT ", || status(403, json!({"message": "No permission"})));
    failed(&call("unsure", &forbidden, "write", &args), 4, &["No permission", "not changed: Title: Notes -> New"]);
}
