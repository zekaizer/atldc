//! Runs the commands that link an issue, against servers of the test's own. The answers have the shape that Jira 9.12
//! gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

/// What Jira sends if there is nothing to send and the client takes gzip.
const EMPTY: &[u8] = b"\x1f\x8b\x08\0\0\0\0\0\0\xff\0\0\0\xff\xff\x03\0\0\0\0\0\0\0\0\0";

fn blocks() -> Value {
    json!({"id": "10000", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"})
}

fn relates() -> Value {
    json!({"id": "10003", "name": "Relates", "inward": "relates to", "outward": "relates to"})
}

fn issue(key: &str, title: &str, links: Value) -> Value {
    json!({"key": key, "fields": {"summary": title, "status": {"name": "Open"}, "issuelinks": links}})
}

/// The links to web pages of PROJ-1. The first page has two, and Confluence made the last one.
fn web_links() -> Value {
    let page = |url: &str, title: &str| json!({"url": url, "title": title, "icon": {}, "status": {"icon": {}}});
    json!([
        {"id": 601, "application": {}, "object": page("https://ci.example.com/job/77", "Build 77")},
        {"id": 602, "application": {}, "object": page("https://ci.example.com/job/77", "https://ci.example.com/job/77")},
        {"id": 603, "globalId": "appId=1&pageId=5", "application": {"type": "com.atlassian.confluence"},
         "relationship": "mentioned in", "object": page("https://wiki.example.com/pages/viewpage.action?pageId=5", "Page")}
    ])
}

/// Jira as it is before a test: PROJ-1 is blocked by PROJ-3, and PROJ-3 relates to it, twice.
fn answer(line: &str) -> Reply {
    let link = |id: &str, kind: Value, side: &str, key: &str, title: &str| json!({"id": id, "type": kind, side: issue(key, title, Value::Null)});
    let kinds = json!([
        blocks(), relates(),
        {"id": "10004", "name": "Cause", "inward": "is caused by", "outward": "causes"},
        {"id": "10005", "name": "Problem", "inward": "is caused by", "outward": "Causes"}
    ]);
    let links = json!([
        link("501", blocks(), "inwardIssue", "PROJ-3", "Fix"),
        link("502", relates(), "inwardIssue", "PROJ-3", "Fix"),
        link("503", relates(), "outwardIssue", "PROJ-3", "Fix")
    ]);
    let Some((path, _)) = line.split_once("?fields=summary%2Cstatus%2Cissuelinks") else {
        return match line {
            "GET /rest/api/2/myself" => ok(json!({"name": "kim", "displayName": "Kim"})),
            "GET /rest/api/2/issueLinkType" => ok(json!({"issueLinkTypes": kinds})),
            "POST /rest/api/2/issueLink" => {
                Reply { body: EMPTY.into(), ..status(201, Value::Null) }.header("Content-Encoding", "gzip")
            }
            line if line.starts_with("DELETE /rest/api/2/issueLink/50") => {
                Reply { body: vec![], ..status(204, Value::Null) }
            }
            "GET /rest/api/2/issue/PROJ-1/remotelink" => ok(web_links()),
            "GET /rest/api/2/issue/PROJ-2/remotelink" => ok(json!([])),
            "POST /rest/api/2/issue/PROJ-1/remotelink" => status(201, json!({"id": 604, "self": "x"})),
            line if line.starts_with("DELETE /rest/api/2/issue/PROJ-1/remotelink/60") => {
                Reply { body: vec![], ..status(204, Value::Null) }
            }
            _ => panic!("{line}"),
        };
    };
    match path {
        "GET /rest/api/2/issue/PROJ-1" => ok(issue("PROJ-1", "Login fails", links)),
        "GET /rest/api/2/issue/PROJ-2" => ok(issue("PROJ-2", "Crash at start", json!([]))),
        // Jira finds a key in any capitals.
        "GET /rest/api/2/issue/PROJ-3" | "GET /rest/api/2/issue/proj-3" => ok(issue("PROJ-3", "Fix", json!([]))),
        // It was moved to another project.
        "GET /rest/api/2/issue/OLD-7" => ok(issue("PROJ-2", "Crash at start", json!([]))),
        _ => status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})),
    }
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

fn call(name: &str, server: &Server, args: &[&str]) -> Out {
    run(name, &lab(server), &[&args[..1], &["issue"], &args[1..]].concat())
}

/// The requests that change the server, with their bodies.
fn changes(server: &Server) -> Vec<(String, Value)> {
    let requests = server.requests.lock().expect("requests");
    let changes = requests.iter().filter(|request| !request.line.starts_with("GET "));
    changes.map(|r| (r.line.clone(), serde_json::from_slice(&r.body).unwrap_or_default())).collect()
}

/// Checks that `args` make the requests `expected` and show `lines`, and that a preview shows the same and makes none.
#[track_caller]
fn changed(name: &str, args: &[&str], expected: &[(&str, Value)], lines: &str) {
    let server = server();
    let out = call(name, &server, &[&["preview"], args].concat());
    done(&out);
    assert!(out.stdout.starts_with("Preview: nothing was changed. "), "{}", out.stdout);
    assert!(out.stdout.ends_with(&format!("\n\nChange of issue PROJ-1 Login fails\n{lines}")), "{}", out.stdout);
    assert_eq!(changes(&server), []);

    let out = call(name, &server, &[&["write"], args].concat());
    done(&out);
    let head = format!("Changed issue PROJ-1 Login fails\n{}/browse/PROJ-1 (server lab)\n", server.url);
    assert_eq!(out.stdout, format!("{head}{lines}"));
    let expected: Vec<_> = expected.iter().map(|(line, body)| ((*line).to_owned(), body.clone())).collect();
    assert_eq!(changes(&server), expected);
}

#[track_caller]
fn refused(name: &str, args: &[&str], code: i32, words: &[&str]) {
    for grade in ["preview", "write"] {
        let server = server();
        failed(&call(name, &server, &[&[grade], args].concat()), code, words);
        assert_eq!(changes(&server), []);
    }
}

#[test]
fn a_link_reads_as_a_sentence() {
    let sent = |kind: &str, inward: &str, outward: &str| {
        let body = json!({"type": {"name": kind}, "inwardIssue": {"key": inward}, "outwardIssue": {"key": outward}});
        [("POST /rest/api/2/issueLink", body)]
    };
    let link = |name: &str, relation: &str, other: &str, expected: &[(&str, Value)], line: &str| {
        changed(name, &["link", "PROJ-1", relation, other], expected, &format!("Link: - -> {line}\n"));
    };
    let blocked = sent("Blocks", "PROJ-2", "PROJ-1");
    link("blocks", "blocks", "PROJ-2", &sent("Blocks", "PROJ-1", "PROJ-2"), "blocks PROJ-2 Crash at start (Open)");
    link("blocked", "Is Blocked By", "PROJ-2", &blocked, "is blocked by PROJ-2 Crash at start (Open)");
    link(
        "relates",
        "relates to",
        "PROJ-2",
        &sent("Relates", "PROJ-1", "PROJ-2"),
        "relates to PROJ-2 Crash at start (Open)",
    );
    // The other direction of a link that is there is another link.
    link("reverse", "blocks", "PROJ-3", &sent("Blocks", "PROJ-1", "PROJ-3"), "blocks PROJ-3 Fix (Open)");
    // Two types have this phrase but for the capitals.
    link("exact", "Causes", "PROJ-2", &sent("Problem", "PROJ-1", "PROJ-2"), "Causes PROJ-2 Crash at start (Open)");
    // What the refusal of an open phrase gives.
    let caused = sent("Problem", "PROJ-2", "PROJ-1");
    let line = "is caused by (Problem) PROJ-2 Crash at start (Open)";
    link("full", "is caused by (Problem)", "PROJ-2", &caused, line);
    link("full-capitals", "Is caused by (problem)", "PROJ-2", &caused, line);
    link("moved", "blocks", "OLD-7", &sent("Blocks", "PROJ-1", "PROJ-2"), "blocks PROJ-2 Crash at start (Open)");
}

/// Jira would answer 201 and leave the link as it is.
#[test]
fn a_link_that_is_there_is_no_change() {
    for (at, relation) in ["is blocked by", "relates to"].into_iter().enumerate() {
        for grade in ["preview", "write"] {
            let server = server();
            let args = [grade, "link", "PROJ-1", relation, "PROJ-3"];
            let out = call(&format!("there-{at}"), &server, &args);
            done(&out);
            let expected = format!(
                "No change of issue PROJ-1 Login fails, which has this link already: {relation} PROJ-3 Fix (Open)\n{}/browse/PROJ-1 (server lab)\n",
                server.url
            );
            assert_eq!(out.stdout, expected);
            let found = json_of(&call(&format!("there-{at}"), &server, &[&args[..], &["--json"]].concat()));
            let name = format!("issue PROJ-1 Login fails, which has this link already: {relation} PROJ-3 Fix (Open)");
            let url = format!("{}/browse/PROJ-1", server.url);
            let expected = match grade {
                "preview" => json!({"server": "lab", "name": name, "url": url, "changes": [], "requests": []}),
                _ => json!({"server": "lab", "name": name, "url": url, "changed": [], "responses": []}),
            };
            assert_eq!(found, expected);
            assert_eq!(changes(&server), []);
        }
    }
}

#[test]
fn a_link_that_cannot_be_made_is_refused_with_what_can() {
    let all = "blocks, is blocked by, relates to, causes, is caused by (Cause), Causes, is caused by (Problem)";
    refused("relation", &["link", "PROJ-1", "stops", "PROJ-2"], 2, &["\"stops\"", all]);
    refused("type", &["link", "PROJ-1", "Problem", "PROJ-2"], 2, &["\"Problem\"", all]);
    let each = "\"is caused by\"; give one of these: \"is caused by (Cause)\", \"is caused by (Problem)\"";
    refused("both", &["link", "PROJ-1", "is caused by", "PROJ-2"], 2, &[each]);
    let each = "\"CAUSES\"; give one of these: \"causes (Cause)\", \"Causes (Problem)\"";
    refused("both", &["link", "PROJ-1", "CAUSES", "PROJ-2"], 2, &[each]);
    refused("itself", &["link", "PROJ-1", "blocks", "PROJ-1"], 2, &["PROJ-1", "itself"]);
    refused("no-other", &["link", "PROJ-1", "blocks", "PROJ-9"], 4, &["issue PROJ-9", "Issue Does Not Exist"]);
    refused("no-issue", &["link", "PROJ-8", "blocks", "PROJ-2"], 4, &["issue PROJ-8", "Issue Does Not Exist"]);
    refused("no-key", &["link", "PROJ-1", "blocks", "that one"], 2, &["\"that one\"", "issue key"]);
}

#[test]
fn a_link_is_removed_without_allow_delete() {
    let gone = |id: &str| (format!("DELETE /rest/api/2/issueLink/{id}"), Value::Null);
    let unlink = |name: &str, relation: &str, ids: &[&str]| {
        let gone: Vec<_> = ids.iter().map(|id| gone(id)).collect();
        let gone: Vec<_> = gone.iter().map(|(line, body)| (line.as_str(), body.clone())).collect();
        let line = format!("Link: {} PROJ-3 Fix (Open) -> -\n", relation.to_lowercase());
        changed(name, &["unlink", "PROJ-1", relation, "PROJ-3"], &gone, &line.repeat(ids.len()));
    };
    unlink("unlink", "Is blocked by", &["501"]);
    // Both read as the same sentence.
    unlink("unlink-both", "relates to", &["502", "503"]);
}

/// As `issue link` finds it.
#[test]
fn a_link_is_found_by_any_key_of_the_other_issue() {
    let gone = [("DELETE /rest/api/2/issueLink/501", Value::Null)];
    let line = "Link: is blocked by PROJ-3 Fix (Open) -> -\n";
    changed("small-key", &["unlink", "PROJ-1", "is blocked by", "proj-3"], &gone, line);

    // PROJ-2 was OLD-7 before a move.
    let server = Server::by_line(|line, _| {
        let link =
            json!({"id": "508", "type": blocks(), "outwardIssue": issue("PROJ-2", "Crash at start", Value::Null)});
        match line.starts_with("GET /rest/api/2/issue/PROJ-1?") {
            true => ok(issue("PROJ-1", "Login fails", json!([link]))),
            false => answer(line),
        }
    });
    done(&call("old-key", &server, &["write", "unlink", "PROJ-1", "blocks", "OLD-7"]));
    assert_eq!(changes(&server), [("DELETE /rest/api/2/issueLink/508".to_owned(), Value::Null)]);
    let out = call("old-key", &server, &["preview", "unlink", "PROJ-1", "is blocked by", "OLD-7"]);
    failed(&out, 2, &["no link \"is blocked by\" PROJ-2; it has: blocks PROJ-2 Crash at start (Open)"]);

    refused("gone-key", &["unlink", "PROJ-1", "blocks", "PROJ-9"], 4, &["issue PROJ-9", "Issue Does Not Exist"]);
}

/// PROJ-1 as `answer` gives it, but with links of three types to PROJ-3 that read as "causes" in capitals or not.
fn causing(line: &str) -> Reply {
    if !line.starts_with("GET /rest/api/2/issue/PROJ-1?") {
        return answer(line);
    }
    let link = |id: &str, name: &str, outward: &str| {
        let kind = json!({"name": name, "inward": "is caused by", "outward": outward});
        json!({"id": id, "type": kind, "outwardIssue": issue("PROJ-3", "Fix", Value::Null)})
    };
    let links = [link("505", "Cause", "causes"), link("506", "Incident", "causes"), link("507", "Problem", "Causes")];
    ok(issue("PROJ-1", "Login fails", json!(links)))
}

#[test]
fn only_a_link_of_one_type_is_removed() {
    let unlink = |grade: &str, relation: &str| {
        let server = Server::by_line(|line, _| causing(line));
        let out = call("one-type", &server, &[grade, "unlink", "PROJ-1", relation, "PROJ-3"]);
        (out, changes(&server))
    };
    for (relation, id, shown) in [
        ("Causes", "507", "Causes"),
        ("causes (Incident)", "506", "causes (Incident)"),
        ("Causes (cause)", "505", "causes (Cause)"),
        ("causes (problem)", "507", "Causes (Problem)"),
    ] {
        let (out, changed) = unlink("write", relation);
        done(&out);
        assert!(out.stdout.ends_with(&format!(")\nLink: {shown} PROJ-3 Fix (Open) -> -\n")), "{}", out.stdout);
        assert_eq!(changed, [(format!("DELETE /rest/api/2/issueLink/{id}"), Value::Null)], "{relation}");
    }
    for (relation, all) in [
        ("causes", &["causes (Cause)", "causes (Incident)"][..]),
        ("CAUSES", &["causes (Cause)", "causes (Incident)", "Causes (Problem)"]),
    ] {
        for grade in ["preview", "write"] {
            let (out, changed) = unlink(grade, relation);
            let all: Vec<_> = all.iter().map(|one| format!("{one:?}")).collect();
            failed(&out, 2, &[&format!("{relation:?}; give one of these: {}\n", all.join(", "))]);
            assert_eq!(changed, []);
        }
    }
    let (out, _) = unlink("write", "causes (Blocks)");
    failed(&out, 2, &["no link \"causes (Blocks)\" PROJ-3; it has: causes PROJ-3"]);
}

/// Rust writes an accent of its own as an escape in a text for debugging.
#[test]
fn a_refusal_gives_a_relation_as_it_is_to_be_typed() {
    let kinds = ["A", "B"].map(|name| json!({"name": name, "inward": "de\u{301}pend de", "outward": "bloque"}));
    let server = Server::by_line(move |line, _| match line {
        "GET /rest/api/2/issueLinkType" => ok(json!({"issueLinkTypes": kinds})),
        _ => answer(line),
    });
    let out = call("typed", &server, &["preview", "link", "PROJ-1", "de\u{301}pend de", "PROJ-2"]);
    failed(&out, 2, &["give one of these: \"de\u{301}pend de (A)\", \"de\u{301}pend de (B)\"\n"]);
}

/// One of another type with the same phrase does not count.
#[test]
fn a_link_of_the_same_type_is_known() {
    let link = |relation: &str| {
        let server = Server::by_line(|line, _| causing(line));
        let out = call("same-type", &server, &["write", "link", "PROJ-1", relation, "PROJ-3"]);
        done(&out);
        (out.stdout, changes(&server).len())
    };
    let (text, changed) = link("causes (Cause)");
    assert!(text.contains("which has this link already: causes (Cause) PROJ-3 Fix (Open)\n"), "{text}");
    assert_eq!(changed, 0);
}

#[test]
fn a_link_that_is_not_there_is_refused_with_those_that_are() {
    let all = "is blocked by PROJ-3 Fix (Open), relates to PROJ-3 Fix (Open), relates to PROJ-3 Fix (Open)";
    refused("no-link", &["unlink", "PROJ-1", "blocks", "PROJ-3"], 2, &["issue PROJ-1", "\"blocks\" PROJ-3", all]);
    refused("no-link", &["unlink", "PROJ-1", "is blocked by", "PROJ-2"], 2, &["PROJ-2", all]);
    refused("no-links", &["unlink", "PROJ-2", "blocks", "PROJ-1"], 2, &["issue PROJ-2", "it has no links"]);
}

#[test]
fn a_failure_says_which_links_are_gone() {
    let server = Server::by_line(|line, _| match line {
        "DELETE /rest/api/2/issueLink/503" => status(500, json!({"errorMessages": ["Busy"]})),
        _ => answer(line),
    });
    let words =
        ["500: Busy", "may have been changed all the same: Link: relates to PROJ-3", "; changed: Link: relates to"];
    failed(&call("half", &server, &["write", "unlink", "PROJ-1", "relates to", "PROJ-3"]), 1, &words);
    let server = Server::by_line(|line, _| match line {
        "POST /rest/api/2/issueLink" => status(403, json!({"errorMessages": ["No permission"]})),
        _ => answer(line),
    });
    let words = ["403: No permission", "; not changed: Link: - -> blocks PROJ-2"];
    failed(&call("forbidden", &server, &["write", "link", "PROJ-1", "blocks", "PROJ-2"]), 4, &words);
}

#[test]
fn a_web_page_is_linked() {
    let link = |name: &str, args: &[&str], url: &str, title: &str, shown: &str| {
        let body = json!({"object": {"url": url, "title": title}});
        let expected = [("POST /rest/api/2/issue/PROJ-1/remotelink", body)];
        changed(name, &[&["link-url", "PROJ-1"], args].concat(), &expected, &format!("Web link: - -> {shown}\n"));
    };
    let page = "https://wiki.example.com/pages/viewpage.action?pageId=123456";
    link("page", &[page, "--title", "Deploy guide"], page, "Deploy guide", &format!("Deploy guide <{page}>"));
    // Jira wants a title.
    link("no-title", &[page], page, page, &format!("<{page}>"));
    let encoded = "https://wiki.example.com/display/DEV/%EB%B0%B0%ED%8F%AC";
    link("korean", &["https://wiki.example.com/display/DEV/배포"], encoded, encoded, &format!("<{encoded}>"));
}

/// Jira would make another link to the same page.
#[test]
fn a_web_page_is_linked_once() {
    let url = "https://ci.example.com/job/77";
    for options in [&[][..], &["--title", "Build 77"]] {
        for grade in ["preview", "write"] {
            let server = server();
            let out = call("page-there", &server, &[&[grade, "link-url", "PROJ-1", url], options].concat());
            done(&out);
            let known = format!("which has this link already: Build 77 <{url}>");
            let browse = format!("{}/browse/PROJ-1 (server lab)", server.url);
            assert_eq!(out.stdout, format!("No change of issue PROJ-1 Login fails, {known}\n{browse}\n"));
            assert_eq!(changes(&server), []);
        }
    }
    let words = [&*format!("has a link to it already: Build 77 <{url}> and <{url}>; "), "issue unlink-url"];
    refused("other-title", &["link-url", "PROJ-1", url, "--title", "Build"], 2, &words);
}

/// Its app and relationship would be gone for good.
#[test]
fn a_link_of_another_app_is_not_to_be_removed_for_its_title() {
    let url = "https://wiki.example.com/pages/viewpage.action?pageId=5";
    let shown = format!("already: mentioned in Page <{url}>, made by another app");
    for grade in ["preview", "write"] {
        let server = server();
        let out = call("app-link", &server, &[grade, "link-url", "PROJ-1", url, "--title", "Guide"]);
        failed(&out, 2, &[&format!("{shown}; without --title this is no change\n")]);
        let out = call("app-link", &server, &[grade, "link-url", "PROJ-1", url]);
        done(&out);
        assert!(out.stdout.contains(&format!("{shown}\n")), "{}", out.stdout);
        assert_eq!(changes(&server), []);
    }
}

#[test]
fn what_is_no_web_page_is_not_linked() {
    for url in ["javascript:alert(1)", "wiki.example.com/x", "file:///etc/passwd", "PROJ-2"] {
        refused("no-page", &["link-url", "PROJ-1", url], 2, &[url, "http://"]);
    }
    refused("no-page", &["link-url", "PROJ-9", "https://ci.example.com"], 4, &["issue PROJ-9"]);
}

#[test]
fn a_web_page_is_unlinked_without_allow_delete() {
    let gone = |id: &str| format!("DELETE /rest/api/2/issue/PROJ-1/remotelink/{id}");
    let url = "https://ci.example.com/job/77";
    let lines = format!("Web link: Build 77 <{url}> -> -\nWeb link: <{url}> -> -\n");
    let expected = [gone("601"), gone("602")];
    let expected: Vec<_> = expected.iter().map(|line| (line.as_str(), Value::Null)).collect();
    changed("unlink-page", &["unlink-url", "PROJ-1", url], &expected, &lines);
    let url = "https://wiki.example.com/pages/viewpage.action?pageId=5";
    let line = format!("Web link: mentioned in Page <{url}>, made by another app -> -\n");
    changed("unlink-mention", &["unlink-url", "PROJ-1", url], &[(&gone("603"), Value::Null)], &line);

    let words =
        ["issue PROJ-1", "no link to https://x.example.com/", "Build 77 <https://ci", "mentioned in Page <https"];
    refused("no-page-link", &["unlink-url", "PROJ-1", "https://x.example.com"], 2, &words);
    let words = ["issue PROJ-2", "it has no links to web pages"];
    refused("no-page-links", &["unlink-url", "PROJ-2", "https://x.example.com"], 2, &words);
}
