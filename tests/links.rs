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
            _ => panic!("{line}"),
        };
    };
    match path {
        "GET /rest/api/2/issue/PROJ-1" => ok(issue("PROJ-1", "Login fails", links)),
        "GET /rest/api/2/issue/PROJ-2" => ok(issue("PROJ-2", "Crash at start", json!([]))),
        "GET /rest/api/2/issue/PROJ-3" => ok(issue("PROJ-3", "Fix", json!([]))),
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
            let expected = match grade {
                "preview" => json!({"server": "lab", "requests": []}),
                _ => json!({"server": "lab", "changed": [], "responses": []}),
            };
            assert_eq!(found, expected);
            assert_eq!(changes(&server), []);
        }
    }
}

#[test]
fn a_link_that_cannot_be_made_is_refused_with_what_can() {
    let all = "blocks, is blocked by, relates to, causes, is caused by, Causes";
    refused("relation", &["link", "PROJ-1", "stops", "PROJ-2"], 2, &["\"stops\"", all]);
    refused("type", &["link", "PROJ-1", "Problem", "PROJ-2"], 2, &["\"Problem\"", all]);
    refused("both", &["link", "PROJ-1", "is caused by", "PROJ-2"], 2, &["\"is caused by\"", "Cause, Problem"]);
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
