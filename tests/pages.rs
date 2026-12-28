//! Runs the commands that change a page but not its body, against servers of the test's own. The answers have the shape
//! that Confluence 7.19 and 9.2 give.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

const GRADES: [&str; 2] = ["preview", "write"];

/// Each page with its space, its title and the pages above it.
const PAGES: [(&str, &str, &str, &[&str]); 9] = [
    ("10", "DEV", "Home", &[]),
    ("12", "DEV", "Archive", &["10"]),
    ("123", "DEV", "Notes", &["10"]),
    ("124", "DEV", "Details", &["10", "123"]),
    ("20", "OPS", "Team", &[]),
    ("30", "DEV", "Index", &[]),
    ("5", "DEV", "News", &[]),
    ("40", "DEV", "Staff", &[]),
    ("41", "DEV", "Plan", &["40"]),
];

/// Who can view the page by a restriction of its own.
fn limits(id: &str) -> Value {
    let users = if id == "40" { json!([{"username": "lee", "displayName": "Lee"}]) } else { json!([]) };
    json!({"read": {"restrictions": {"user": {"results": users}, "group": {"results": []}}}})
}

fn content(id: &str) -> Option<Value> {
    let (_, space, title, above) = PAGES.iter().find(|(known, ..)| *known == id)?;
    let above = above.iter().filter_map(|id| PAGES.iter().find(|(known, ..)| known == id));
    let page = |id, title| json!({"id": id, "type": "page", "title": title, "restrictions": limits(id)});
    let above: Vec<_> = above.map(|(id, _, title, _)| page(id, title)).collect();
    let by = json!({"username": "kim", "displayName": "Kim"});
    let label = |prefix: &str, name: &str| json!({"prefix": prefix, "name": name, "id": "1"});
    let labels = [label("global", "old"), label("my", "favourite"), label("global", "web")];
    let labels = if id == "123" { &labels[..] } else { &[] };
    Some(json!({
        "id": id, "type": if id == "5" { "blogpost" } else { "page" }, "status": "current", "title": title,
        "space": {"key": space, "name": "Development"}, "ancestors": above, "restrictions": limits(id),
        "version": {"number": 7, "when": "2026-12-25T02:59:51.436Z", "by": by},
        "metadata": {"labels": {"results": labels, "start": 0, "limit": 200, "size": labels.len()}},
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
        "POST /rest/api/content/123/label" => ok(json!({"results": [], "size": 0})),
        "DELETE /rest/api/content/123/label" => Reply { body: vec![], ..status(204, Value::Null) },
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

/// Confluence 9.2 takes such a change with success and makes no version, so "Changed" would be untrue.
#[test]
fn a_title_and_a_place_that_a_page_has_are_no_change() {
    for (args, name) in [
        (["rename", "123", "--title", "Notes"], "page 123 Notes, which has this title already"),
        (["rename", "5", "--title", "News"], "blogpost 5 News, which has this title already"),
        (["move", "123", "--parent", "10"], "page 123 Notes, which is below page 10 Home already"),
        // Without a look at the restriction, which holds as before.
        (["move", "41", "--parent", "40"], "page 41 Plan, which is below page 40 Staff already"),
    ] {
        for grade in GRADES {
            let server = server();
            let out = call("same", &server, grade, &args);
            done(&out);
            let url = format!("{}/pages/viewpage.action?pageId={}", server.url, args[1]);
            assert_eq!(out.stdout, format!("No change of {name}\n{url} (server lab)\n"));
            assert_eq!(changes(&server), []);
        }
    }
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

/// The page and those below it have the restrictions of the pages above. Others may read them as soon as they are gone.
#[test]
fn a_page_leaves_a_restriction_only_if_told_so() {
    let lost = "only Lee (lee) can view page 40 Staff; the new place has no such restriction";
    let words = [lost, "nothing was changed; --allow-loss moves the page all the same"];
    refused("restricted", &["move", "41", "--parent", "12"], 2, &words);

    let put = |parent: &str| json!({"type": "page", "title": "Plan", "ancestors": [{"id": parent}], "version": {"number": 8}});
    let lines = format!("Parent: 40 Staff -> 12 Archive (the pages below move along)\nLost: {lost}\n");
    let args = ["move", "41", "--parent", "12", "--allow-loss"];
    check("restricted", &args, "page 41 Plan", "41", &lines, &[("PUT /rest/api/content/41", put("12"))]);

    // One of the page itself goes along.
    let put = json!({"type": "page", "title": "Staff", "ancestors": [{"id": "12"}], "version": {"number": 8}});
    let lines = "Parent: - -> 12 Archive (the pages below move along)\n";
    check("own", &["move", "40", "--parent", "12"], "page 40 Staff", "40", lines, &[("PUT /rest/api/content/40", put)]);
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
fn a_page_gets_labels_and_loses_others() {
    let post = |names: &[&str]| {
        let all = names.iter().map(|name| json!({"prefix": "global", "name": name}));
        ("POST /rest/api/content/123/label", Value::Array(all.collect()))
    };
    let delete = |line| (line, Value::Null);
    let web = "DELETE /rest/api/content/123/label?name=web";
    for (options, lines, expected) in [
        (&["--add", "New"][..], "Labels: old, web -> old, web, new\n", vec![post(&["new"])]),
        (&["--add", "b, a,c", "--add", "B"], "Labels: old, web -> old, web, a, b, c\n", vec![post(&["a", "b", "c"])]),
        // As with the labels of an issue, one that is there already does no harm.
        (&["--add", "web"], "Labels: old, web -> old, web\n", vec![post(&["web"])]),
        (&["--remove", "WEB"], "Labels: old, web -> old\n", vec![delete(web)]),
        (
            &["--remove", "web,old", "--remove", "web"],
            "Labels: old, web -> web\nLabels: web -> -\n",
            vec![delete("DELETE /rest/api/content/123/label?name=old"), delete(web)],
        ),
        (
            &["--remove", "web", "--add", "분류"],
            "Labels: old, web -> old, web, 분류\nLabels: old, web, 분류 -> old, 분류\n",
            vec![post(&["분류"]), delete(web)],
        ),
    ] {
        check("label", &[&["label", "123"], options].concat(), "page 123 Notes", "123", lines, &expected);
    }
    let odd = "a~\"$%'+-/=\\_`{|}😀";
    let long = "x".repeat(255);
    for label in [odd, &long] {
        let lines = format!("Labels: old, web -> old, web, {label}\n");
        check("label", &["label", "123", "--add", label], "page 123 Notes", "123", &lines, &[post(&[label])]);
    }
}

#[test]
fn a_label_that_cannot_be_is_refused() {
    for (options, words) in [
        (&["--add", "two words"][..], &["two words", "no space"][..]),
        (&["--add", "a,"], &["--add"]),
        (&["--remove", ""], &["--remove"]),
        (&["--remove", "nope", "--add", "x"], &["page 123 Notes has no label nope; it has: old, web\n"]),
        (&["--remove", "favourite"], &["has no label favourite"]),
        (&["--add", "web", "--remove", "Web"], &["web", "--add and --remove"]),
    ] {
        refused("no-label", &[&["label", "123"], options].concat(), 2, words);
    }
    for label in [".", ":", ";", "!", "?", "&", "#", "*", "^", "@", "(", ")", "[", "]", "<", ">"] {
        let label = format!("v1{label}2");
        let words = [&*format!("'{label}'"), "cannot have one of . : ; ! ? & # * ^ @ ( ) [ ] < > in it"];
        refused("no-label", &["label", "123", "--add", &format!("web,{label}")], 2, &words);
        // A page may have it from somewhere else.
        refused("no-label", &["label", "123", "--remove", &label], 2, &[&format!("has no label {label}; it has: old")]);
    }
    refused("no-label", &["label", "123", "--add", "~kim"], 2, &["'~kim'", "or start with ~"]);
    for long in ["x".repeat(256), "😀".repeat(128)] {
        refused("no-label", &["label", "123", "--add", &long], 2, &["at most 255 characters"]);
    }
    refused("no-label", &["label", "124", "--remove", "web"], 2, &["has no label web; it has: -"]);
    refused("no-label", &["label", "778", "--add", "web"], 4, &["778 is no page; its type is comment"]);
}

#[test]
fn a_label_that_is_left_is_named() {
    let args = ["label", "123", "--add", "new", "--remove", "web"];
    let server = server_but("DELETE ", || status(404, json!({"message": "No label found : web"})));
    let words = [
        "No label found",
        "; changed: Labels: old, web -> old, web, new; not changed: Labels: old, web, new -> old, new",
    ];
    failed(&call("label-left", &server, "write", &args), 4, &words);
    let server = server_but("POST ", || ok(json!({"message": "Blocked"})));
    failed(&call("label-left", &server, "write", &args), 1, &["does not name", "may have been changed all the same"]);
}

#[test]
fn json_has_the_requests_and_the_answers() {
    let server = server();
    let args = ["rename", "123", "--title", "New", "--json"];
    let body = json!({"type": "page", "title": "New", "version": {"number": 8}});
    let url = format!("{}/rest/api/content/123", server.url);
    let browse = format!("{}/pages/viewpage.action?pageId=123", server.url);
    let expected = json!({
        "server": "lab", "name": "page 123 Notes", "url": browse, "changes": ["Title: Notes -> New"],
        "requests": [{"method": "PUT", "url": url, "body": body}]
    });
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
