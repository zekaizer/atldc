//! Runs the built binary against servers of the test's own. The answers have the shape that Jira 9.12 and
//! Confluence 9.2 give.

mod common;

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};

use common::{Reply, Server, TOKEN, done, failed, json_of, lab, lab_with_macros, ok, run, status};

fn issue() -> Value {
    let kim = json!({"name": "kim", "displayName": "Kim", "active": true});
    json!({
        "key": "PROJ-1",
        "names": {"summary": "Summary", "status": "Status", "assignee": "Assignee", "customfield_10001": "Epic Link",
                  "customfield_10002": "Team", "customfield_10003": "Odd", "customfield_10004": "개발", "customfield_10005": "순위", "customfield_10006": "Sprint", "resolution": "Resolution", "labels": "Labels",
                  "environment": "환경", "customfield_10007": "Test plan",
                  "issuelinks": "Linked Issues", "subtasks": "Sub-Tasks", "parent": "Parent",
                  "description": "Description", "comment": "Comment"},
        "schema": {
            "customfield_10001": {"type": "any", "custom": "com.pyxis.greenhopper.jira:gh-epic-link"},
            "customfield_10004": {"custom": "com.atlassian.jira.plugins.jira-development-integration-plugin:devsummary"},
            "customfield_10005": {"custom": "com.pyxis.greenhopper.jira:gh-lexo-rank"},
            "customfield_10007": {"custom": "com.atlassian.jira.plugin.system.customfieldtypes:textarea"}},
        "fields": {
            "customfield_10006": [
                "com.atlassian.greenhopper.service.sprint.Sprint@5bbe[id=1,rapidViewId=1,state=CLOSED,name=Sprint 1, a,startDate=<null>,goal=x]",
                "com.atlassian.greenhopper.service.sprint.Sprint@6bbe[id=2,rapidViewId=1,state=ACTIVE,name=Sprint 2,startDate=<null>,goal=<null>]"],
            "customfield_10004": "{summaryBean=com.atlassian.SummaryBean@57c83bae[]}", "customfield_10005": "0|i0006v:",
            "summary": "Login fails", "status": {"name": "Open", "id": "1"}, "assignee": kim, "resolution": null,
            "labels": ["a", "b"], "customfield_10001": "PROJ-9", "customfield_10002": {"value": "Core", "id": "7"},
            "customfield_10003": {"unknown": 1},
            "issuelinks": [
                {"type": {"inward": "is blocked by", "outward": "blocks"},
                 "outwardIssue": {"key": "PROJ-3", "fields": {"summary": "Release", "status": {"name": "In Progress"}}}},
                {"type": {"inward": "is blocked by", "outward": "blocks"},
                 "inwardIssue": {"key": "PROJ-4", "fields": {"summary": "Fix", "status": {"name": "Done"}}}}],
            "subtasks": [{"key": "PROJ-5", "fields": {"summary": "Write tests", "status": {"name": "Open"}}},
                         {"key": "PROJ-6", "fields": {"summary": "Tell users", "status": {"name": "Done"}}}],
            "parent": {"key": "PROJ-2", "fields": {"summary": "Sign in", "status": {"name": "Open"}}},
            "description": "h2. Steps\r\n# open\r\n#* a_b *{color:red}now{color}*",
            "environment": "Ubuntu {{24.04}}\n", "customfield_10007": "* [Login|https://a.b/c]\r\n* logout",
            "attachment": [{"id": "1", "filename": "a.log"}],
            "comment": {"total": 1, "comments": [
                {"id": "10100", "author": kim, "created": "2026-12-25T10:00:00.000+0900", "body": "Seen in [^a.log], [^a-z] {code}x{code}"}]}
        }
    })
}

fn page(id: &str) -> Value {
    json!({
        "id": id, "type": "page", "title": "Release notes",
        "space": {"key": "DEV", "name": "Development"},
        "version": {"number": 7, "when": "2026-12-25T02:59:51.436Z", "by": {"username": "kim", "displayName": "Kim"}},
        "ancestors": [{"id": "10", "title": "Home"}, {"id": "11", "title": "Releases"}],
        "body": {"storage": {"value": "<p>Hello <ac:emoticon ac:name=\"tick\" /></p>", "representation": "storage"}}
    })
}

#[test]
fn issue_search_lists_the_issues_and_the_total() {
    let hit = |key: &str, assignee: Value| json!({"key": key, "fields": {"summary": "Login | fails", "status": {"name": "Open"}, "assignee": assignee}});
    let results = json!([hit("PROJ-1", json!({"name": "kim", "displayName": "Kim"})), hit("PROJ-2", Value::Null)]);
    let server = Server::start(move |_, _| ok(json!({"startAt": 0, "maxResults": 2, "total": 134, "issues": results})));
    let out = run("issue-search", &lab(&server), &["read", "issue", "search", "project = PROJ & x", "--limit", "2"]);
    done(&out);
    assert_eq!(
        server.lines(),
        [
            "GET /rest/api/2/search?jql=project+%3D+PROJ+%26+x&maxResults=2&fields=summary%2Cstatus%2Cassignee&expand=names"
        ]
    );
    assert!(server.requests.lock().expect("requests")[0].head.contains(&format!("Bearer {TOKEN}\r\n")));
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines[0].starts_with("2 of 134 issues on server lab") && lines[0].contains("--limit"), "{}", lines[0]);
    assert_eq!(
        lines[1..],
        [
            "KEY | STATUS | ASSIGNEE | SUMMARY",
            "PROJ-1 | Open | Kim (kim) | Login | fails",
            "PROJ-2 | Open | - | Login | fails"
        ]
    );
}

/// Some fields as Jira lists them, and an issue that has them.
fn issue_fields(path: &str) -> Reply {
    if path.starts_with("/rest/api/2/search?") {
        let fields = json!({
            "summary": "Login fails", "status": {"name": "Open"}, "priority": {"name": "High"}, "duedate": null,
            "labels": ["a", "b"], "timespent": 5400, "customfield_1": "x".repeat(201) + "\nPROJ-2 | FORGED",
            "issuetype": {"name": "Bug"}
        });
        return ok(json!({"maxResults": 20, "total": 1, "issues": [{"key": "PROJ-1", "fields": fields}]}));
    }
    assert_eq!(path, "/rest/api/2/field");
    let field = |id: &str, name: &str, jql: &[&str]| json!({"id": id, "name": name, "clauseNames": jql});
    let mut epic = field("customfield_5", "에픽 링크", &["cf[5]", "에픽 링크"]);
    epic["schema"] = json!({"type": "any", "custom": "com.pyxis.greenhopper.jira:gh-epic-link", "customId": 5});
    ok(json!([
        epic,
        field("fixVersions", "수정 버전", &["fixVersion"]),
        field("components", "구성 요소", &["component"]),
        field("customfield_6", "Component/s", &["cf[6]", "Component/s"]),
        field("customfield_2", "Priority", &["cf[2]"]),
        field("priority", "Priority", &["priority"]),
        field("issuekey", "Key", &["id", "issue", "issuekey", "key"]),
        field("summary", "Summary", &["summary"]),
        field("status", "Status", &["status"]),
        field("duedate", "Due Date", &["due", "duedate"]),
        field("issuetype", "Issue Type", &["issuetype", "type"]),
        field("labels", "Labels", &["labels"]),
        field("timespent", "Time Spent", &["timespent"]),
        field("customfield_1", "Notes", &["cf[1]", "Notes"]),
        field("customfield_3", "Severity", &["cf[3]", "Severity"]),
        field("customfield_4", "Severity", &["cf[4]", "Severity"])
    ]))
}

#[test]
fn a_search_shows_the_named_fields() {
    let long = format!("{}[characters cut: 17]", "x".repeat(200));
    for (at, (fields, ids, head, row)) in [
        ("priority,Due Date", "priority%2Cduedate", "PRIORITY | DUE DATE", "High | -".to_owned()),
        // One of another app has this name too.
        ("Priority", "priority", "PRIORITY", "High".to_owned()),
        ("key, type ,LABELS,summary", "issuetype%2Clabels", "ISSUE TYPE | LABELS", "Bug | a, b".to_owned()),
        ("due,timespent", "duedate%2Ctimespent", "DUE DATE | TIME SPENT", "- | 1h 30m".to_owned()),
        ("cf[1]", "customfield_1", "NOTES", long),
        ("epic link,Fix Version/s", "customfield_5%2CfixVersions", "에픽 링크 | 수정 버전", "- | -".to_owned()),
        // The own name of another field comes first.
        ("Component/s,component", "customfield_6%2Ccomponents", "COMPONENT/S | 구성 요소", "- | -".to_owned()),
    ]
    .into_iter()
    .enumerate()
    {
        let server = Server::start(|path, _| issue_fields(path));
        let args = ["read", "issue", "search", "x", "--fields", fields];
        let out = run(&format!("search-fields-{at}"), &lab(&server), &args);
        done(&out);
        let expected = format!("1 issue on server lab\nKEY | {head} | SUMMARY\nPROJ-1 | {row} | Login fails\n");
        assert_eq!(out.stdout, expected, "{fields}");
        let search = format!("GET /rest/api/2/search?jql=x&maxResults=20&fields=summary%2C{ids}&expand=names");
        assert_eq!(server.lines(), ["GET /rest/api/2/field".to_owned(), search]);
    }
}

#[test]
fn a_search_for_the_key_and_the_summary_shows_no_more() {
    let server = Server::start(|path, _| issue_fields(path));
    let out = run("key-summary", &lab(&server), &["read", "issue", "search", "x", "--fields", "Key,Summary"]);
    done(&out);
    assert_eq!(out.stdout, "1 issue on server lab\nKEY | SUMMARY\nPROJ-1 | Login fails\n");
}

#[test]
fn a_search_for_a_field_that_is_not_clear_is_not_sent() {
    for (at, (fields, code, words)) in [
        ("severity", 2, &["\"severity\"", "customfield_3, customfield_4"][..]),
        ("status,Date", 4, &["server lab has no field \"Date\"", "Due Date"]),
        ("Issue Types", 4, &["\"Issue Types\"", "Issue Type"]),
        ("nope", 4, &["\"nope\"", "read issue show"]),
        ("status,", 4, &["no field \"\"", "read issue show"]),
    ]
    .into_iter()
    .enumerate()
    {
        let server = Server::start(|path, _| issue_fields(path));
        let args = ["read", "issue", "search", "x", "--fields", fields];
        failed(&run(&format!("unclear-{at}"), &lab(&server), &args), code, words);
        assert_eq!(server.lines(), ["GET /rest/api/2/field"]);
    }
}

/// A field of the server has no name but its number.
#[test]
fn json_of_a_search_has_the_fields_and_their_names() {
    let server = Server::start(|path, _| issue_fields(path));
    let out = run("search-json", &lab(&server), &["read", "issue", "search", "x", "--fields", "Notes", "--json"]);
    done(&out);
    assert!(server.lines()[1].ends_with("&fields=summary%2Ccustomfield_1&expand=names"), "{:?}", server.lines());
}

/// Jira returns 1000 issues at most, whatever the limit in the request.
#[test]
fn a_search_does_not_advise_a_limit_above_that_of_the_server() {
    let server = Server::start(|path, _| match path.contains("/rest/api/2/") {
        true => ok(json!({"maxResults": 1, "total": 9, "issues": [{"key": "PROJ-1"}]})),
        false => ok(json!({"limit": 1, "totalSize": 9, "results": [{"title": "a"}]})),
    });
    for (what, noun) in [("issue", "issues"), ("page", "results")] {
        let first = |limit| {
            let out = run("most", &lab(&server), &["read", what, "search", "x", "--limit", limit]);
            done(&out);
            out.stdout.lines().next().expect("line").to_owned()
        };
        let shown = format!("1 of 9 {noun} on server lab; ");
        assert_eq!(first("1"), format!("{shown}raise --limit or narrow the query for the rest"));
        assert_eq!(
            first("5000"),
            format!("{shown}the server returns no more at once, so narrow the query for the rest")
        );
    }
}

#[test]
fn an_empty_search_says_so() {
    let server = Server::start(|path, _| match path.contains("/rest/api/2/") {
        true => ok(json!({"total": 0, "issues": []})),
        false => ok(json!({"totalSize": 0, "results": []})),
    });
    let out = run("empty", &lab(&server), &["read", "issue", "search", "project = X"]);
    assert_eq!((out.code, out.stdout.as_str()), (Some(0), "0 issues on server lab\n"));
    let out = run("empty", &lab(&server), &["read", "page", "search", "space = X"]);
    assert_eq!((out.code, out.stdout.as_str()), (Some(0), "0 results on server lab\n"));
}

#[test]
fn issue_show_prints_fields_description_and_comments() {
    let mut found = issue();
    found["transitions"] = json!([{"id": "21", "name": "in progress", "to": {"name": "In Progress"}},
                                  {"id": "31", "name": "Close issue", "to": {"name": "Done"}}]);
    let links = json!([
        {"id": 1, "object": {"url": "https://ci.example.com/job/77", "title": "Build 77"}},
        {"id": 2, "relationship": "mentioned in", "object": {"url": "https://wiki.example.com/x/1", "title": "Page"}}]);
    let server = Server::start(move |path, _| ok(if path.ends_with("/remotelink") { &links } else { &found }.clone()));
    let out = run("issue-show", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    done(&out);
    let lines = ["PROJ-1?expand=names%2Cschema%2Ctransitions", "PROJ-1/remotelink"];
    assert_eq!(server.lines(), lines.map(|line| format!("GET /rest/api/2/issue/{line}")));
    let expected = format!(
        "PROJ-1 Login fails
{}/browse/PROJ-1 (server lab)

Body hash: ab261b6891894d15
Status: Open
Can go to: In Progress, Done (Close issue)
Assignee: Kim (kim)
Parent: PROJ-2 Sign in (Open)
Labels: a, b
Epic Link: PROJ-9
Linked Issues: blocks PROJ-3 Release (In Progress), is blocked by PROJ-4 Fix (Done)
Odd: (only in --json)
Sprint: Sprint 1, a (CLOSED), Sprint 2 (ACTIVE)
Sub-Tasks: PROJ-5 Write tests (Open), PROJ-6 Tell users (Done)
Team: Core
Web Links: Build 77 <https://ci.example.com/job/77>, mentioned in Page <https://wiki.example.com/x/1>

Description (Markdown; simplified: colour; --json has the original, but no write takes it):
> ## Steps
>
> 1. open
>    - a_b **now**

Test plan (Markdown):
> - [Login](https://a.b/c)
> - logout

환경 (Markdown):
> Ubuntu `24.04`

Comments: 1, every line of a body starts with >

[10100] Kim (kim), 2026-12-25T10:00:00.000+0900, body hash b36e668b81df6368 (Markdown)
> Seen in [a.log](attachment:a.log), [^a-z]
>
> ```
> x
> ```
",
        server.url
    );
    assert_eq!(out.stdout, expected);
}

/// The issue PROJ-1, which has the answer `links` for its links to web pages.
fn with_web_links(links: impl Fn() -> Reply + Send + 'static) -> Server {
    Server::start(move |path, _| if path.ends_with("/remotelink") { links() } else { ok(issue()) })
}

#[test]
fn links_to_web_pages_are_a_field() {
    let links = json!([{"id": 1, "object": {"url": "https://ci.example.com/job/77", "title": "Build 77"}}]);
    let expected = links.clone();
    let server = with_web_links(move || ok(links.clone()));
    let show = |server: &Server, options: &[&str]| {
        run("web-links", &lab(server), &[&["read", "issue", "show", "PROJ-1"], options].concat())
    };
    let out = show(&server, &["--fields", "Web Links"]);
    done(&out);
    let line = "\nBody hash: ab261b6891894d15\nWeb Links: Build 77 <https://ci.example.com/job/77>\n\n";
    assert!(out.stdout.contains(line), "{}", out.stdout);
    let found = common::json_of(&show(&server, &["--json"]));
    assert_eq!(found["response"]["fields"]["remotelink"], expected);

    let out = show(&with_web_links(|| ok(json!([]))), &[]);
    done(&out);
    assert!(!out.stdout.contains("Web Links"), "{}", out.stdout);

    // An issue that was moved has another key in the answer.
    let server = with_web_links(|| ok(json!([])));
    done(&run("web-links", &lab(&server), &["read", "issue", "show", "OLD-7"]));
    assert_eq!(server.lines()[1], "GET /rest/api/2/issue/PROJ-1/remotelink");
}

/// Jira answers with 403 if an administrator has turned links off.
#[test]
fn an_issue_is_shown_without_its_web_links_if_the_server_does_not_give_them() {
    let error = |code: u16, reason: &str| status(code, json!({"errorMessages": [reason], "errors": {}}));
    let page = || Reply { body: b"<html>Log in</html>".into(), ..ok(Value::Null) };
    let show = |links: Reply| {
        let links = Mutex::new(Some(links));
        let server = with_web_links(move || links.lock().expect("links").take().expect("one request"));
        (run("no-web-links", &lab(&server), &["read", "issue", "show", "PROJ-1"]), server)
    };
    for (links, reason) in [
        (error(403, "Issue linking is currently disabled."), "answered 403: Issue linking is currently disabled.\n"),
        (error(404, "None"), "answered 404: None\n"),
        (error(500, "Busy\nStatus: Done"), "answered 500: Busy Status: Done\n"),
        (
            error(302, "").header("Location", "https://login.example.com/x"),
            "redirects to https://login.example.com/x; ",
        ),
        (page(), "is not JSON; "),
    ] {
        let (out, _server) = show(links);
        done(&out);
        let line = out.stdout.lines().find(|line| line.starts_with("Web Links: ")).expect("a line for them");
        assert!(format!("{line}\n").contains(reason), "{line}");
        assert!(out.stdout.contains("\nDescription ("), "{}", out.stdout);
    }
    let late = || error(429, "").header("Retry-After", "31");
    for (links, code, reason) in [
        (error(401, ""), 3, "does not accept the token"),
        (late(), 5, "rate limit of server lab"),
        (error(0, ""), 1, "server lab"),
    ] {
        failed(&show(links).0, code, &[reason]);
    }
}

#[test]
fn only_the_named_fields_are_shown() {
    let server = Server::start(|_, _| ok(issue()));
    let show =
        |fields: &str| run("only-fields", &lab(&server), &["read", "issue", "show", "PROJ-1", "--fields", fields]);
    let out = show("Team,status, Resolution ,customfield_10005,customfield_10007,Comment");
    done(&out);
    let (head, rest) = out.stdout.split_once(" (server lab)\n\n").expect("head");
    assert!(head.starts_with("PROJ-1 Login fails\n"), "{head}");
    let (fields, rest) = rest.split_once("\nDescription (").expect("description");
    assert_eq!(fields, "Body hash: ab261b6891894d15\nStatus: Open\nResolution: -\nTeam: Core\n순위: 0|i0006v:\n");
    assert!(rest.contains("\nTest plan (Markdown):\n> - [Login]"), "{rest}");
    assert!(rest.contains("\nComments: 1, ") && !rest.contains("환경"), "{rest}");

    // As in a search, capitals do not matter, and the names of JQL work.
    let out = show("STATUS,team");
    done(&out);
    assert!(out.stdout.contains("\nStatus: Open\nTeam: Core\n"), "{}", out.stdout);

    failed(&show("Status,Taem,x"), 4, &["issue PROJ-1 has no field \"Taem\", \"x\""]);
}

/// An issue has only their number.
#[test]
fn the_watchers_are_shown_if_they_are_named() {
    let server = Server::jira(|path| {
        if path.ends_with("/watchers") {
            return ok(json!({"watchCount": 2, "watchers": [{"name": "kim", "displayName": "Kim"}, {"name": "lee"}]}));
        }
        let fields = json!({"summary": "Login fails", "watches": {"watchCount": 2, "isWatching": false}});
        ok(json!({"key": "PROJ-1", "names": {"watches": "Watchers"}, "schema": {}, "fields": fields}))
    });
    let show = |options: &[&str]| {
        let out = run("watchers", &lab(&server), &[&["read", "issue", "show", "PROJ-1"], options].concat());
        done(&out);
        out.stdout
    };
    assert!(show(&["--fields", "watchers"]).contains("\nWatchers: Kim (kim), lee\n"));
    assert_eq!(server.lines().len(), 3);
    assert!(!show(&[]).contains("Watchers"));
    assert_eq!(server.lines().len(), 5);
}

/// How many hours a day has is a setting of the server, so no time is shown in days.
#[test]
fn times_are_shown_in_hours_and_minutes() {
    let names = json!({"timespent": "Time Spent", "timeestimate": "Remaining Estimate", "timeoriginalestimate": "Original Estimate",
                       "aggregatetimespent": "Σ Time Spent", "customfield_1": "Points"});
    let fields = json!({"timespent": 5400, "timeestimate": 0, "timeoriginalestimate": 172_800, "aggregatetimespent": 6,
                        "customfield_1": 5400});
    let server = Server::jira(move |_| ok(json!({"key": "PROJ-1", "names": names, "schema": {}, "fields": fields})));
    let out = run("times", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    done(&out);
    let expected =
        "\nOriginal Estimate: 48h\nPoints: 5400\nRemaining Estimate: 0m\nTime Spent: 1h 30m\nΣ Time Spent: 6s\n";
    assert!(out.stdout.contains(expected), "{}", out.stdout);
}

#[test]
fn an_issue_url_gives_its_key() {
    let server = Server::jira(|_| ok(issue()));
    for path in [
        "/browse/PROJ-1",
        "/browse/PROJ-1?focusedCommentId=5&page=x#comment-5",
        "/projects/PROJ/issues/PROJ-1?filter=all",
        "/secure/RapidBoard.jspa?rapidView=3&selectedIssue=PROJ-1",
    ] {
        done(&run("issue-url", &lab(&server), &["read", "issue", "show", &format!("{}{path}", server.url)]));
        assert_eq!(server.lines().last().expect("request"), "GET /rest/api/2/issue/PROJ-1/remotelink", "{path}");
    }
}

/// The types and fields of the project OPS, two at once.
fn new_issues(path: &str) -> Reply {
    let part = |all: Value| {
        let start = path.split_once("startAt=").expect("start").1.parse().expect("number");
        let all = all.as_array().expect("list");
        let values: Vec<_> = all.iter().skip(start).take(2).collect();
        let is_last = start + 2 >= all.len();
        ok(json!({"startAt": start, "maxResults": 2, "total": all.len(), "isLast": is_last, "values": values}))
    };
    let field = |id: &str, name: &str, required: bool, schema: Value| json!({"fieldId": id, "name": name, "required": required, "schema": schema, "hasDefaultValue": false});
    if path.starts_with("/rest/api/2/issue/createmeta/OPS/issuetypes?") {
        return part(json!([
            {"id": "1", "name": "Task"}, {"id": "2", "name": "Sub-task"}, {"id": "3", "name": "Bug report"}]));
    }
    assert!(path.starts_with("/rest/api/2/issue/createmeta/OPS/issuetypes/3?"), "{path}");
    let mut cause = field("customfield_10001", "Root\ncause", true, json!({"type": "option"}));
    cause["allowedValues"] = json!([{"id": "7", "value": "Code"}, {"id": "8", "value": "Config"}]);
    let mut place = field("customfield_10002", "Place", false, json!({"type": "option-with-child"}));
    place["allowedValues"] =
        json!([{"value": "Seoul", "children": [{"value": "A"}, {"value": "B"}]}, {"value": "Busan"}]);
    let mut priority = field("priority", "Priority", true, json!({"type": "priority"}));
    priority["hasDefaultValue"] = json!(true);
    priority["allowedValues"] = json!([{"id": "1", "name": "High"}]);
    let mut versions = field("fixVersions", "Fix Version/s", false, json!({"type": "array", "items": "version"}));
    versions["allowedValues"] = (1..=23).map(|n| json!({"id": n.to_string(), "name": format!("1.{n}")})).collect();
    let mut project = field("project", "Project", true, json!({"type": "project"}));
    project["allowedValues"] = json!([{"id": "1", "key": "OPS", "name": "Operations"}]);
    let reporter = field("reporter", "Reporter", true, json!({"type": "user"}));
    part(json!([
        reporter,
        priority,
        place,
        versions,
        cause,
        field("summary", "Summary", true, json!({"type": "string"})),
        project,
        field("issuetype", "Issue Type", true, json!({"type": "issuetype"})),
        field("description", "Description", false, json!({"type": "string"})),
        field("customfield_10003", "Due", false, json!({"type": "date"}))
    ]))
}

#[test]
fn the_fields_of_a_new_issue_are_listed() {
    let server = Server::start(|path, _| new_issues(path));
    let fields = ["read", "issue", "fields", "--project", "OPS", "--type"];
    let out = run("new-fields", &lab(&server), &[&fields[..], &["Bug report"]].concat());
    done(&out);
    let expected = "\
10 fields of a new Bug report in project OPS on server lab
NEEDED | ID | TYPE | NAME | VALUES
yes | customfield_10001 | option | Root cause | Code, Config
yes | issuetype | issuetype | Issue Type | given with --type
yes | project | project | Project | given with --project
yes | summary | string | Summary | given with --title
has default | priority | priority | Priority | High
has default | reporter | user | Reporter | -
no | customfield_10002 | option-with-child | Place | Seoul (A, B), Busan
no | customfield_10003 | date | Due | -
no | description | string | Description | given with --body-file
no | fixVersions | array of version | Fix Version/s | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9, 1.10, 1.11, 1.12, \
1.13, 1.14, 1.15, 1.16, 1.17, 1.18, 1.19, 1.20, and 3 more in --json
";
    assert_eq!(out.stdout, expected);
    assert_eq!(server.lines().len(), 7);

    let out = run("new-fields", &lab(&server), &[&fields[..], &["Bug report", "--json"]].concat());
    done(&out);
    let answer: Value = serde_json::from_str(&out.stdout).expect("JSON");
    assert_eq!(answer["response"].as_array().map(Vec::len), Some(10));

    let out = run("new-fields", &lab(&server), &[&fields[..], &["Bug"]].concat());
    failed(&out, 4, &["project OPS has no issue type \"Bug\"", "Task, Sub-task, Bug report"]);
}

#[test]
fn page_search_lists_ids() {
    let results = json!([
        {"content": {"id": "123", "type": "page", "title": "Release notes", "space": {"key": "DEV"}},
         "title": "@@@hl@@@Release@@@endhl@@@ notes", "entityType": "content", "lastModified": "2026-12-25T11:59:47.124Z"},
        {"space": {"key": "OPS"}, "title": "Operations", "entityType": "space", "lastModified": "2026-12-24T00:00:00.000Z"}
    ]);
    let server = Server::start(move |_, _| ok(json!({"results": results, "size": 2, "totalSize": 2})));
    let out = run("page-search", &lab(&server), &["read", "page", "search", "text ~ \"a b\""]);
    done(&out);
    assert_eq!(
        server.lines(),
        ["GET /rest/api/search?cql=text+%7E+%22a+b%22&limit=20&\
             expand=content.space%2Ccontent.ancestors%2Ccontent.version"]
    );
    assert_eq!(
        out.stdout,
        "2 results on server lab
ID | TYPE | SPACE | MODIFIED | TITLE
123 | page | DEV | 2026-12-25T11:59:47.124Z | Release notes
- | space | OPS | 2026-12-24T00:00:00.000Z | Operations
"
    );
}

const PAGE_QUERY: &str = "expand=body.storage%2Cversion%2Cspace%2Cancestors%2Cmetadata.labels%2Cchildren.attachment";

#[test]
fn page_show_prints_the_version_and_the_body_as_markdown() {
    let server = Server::start(|_, _| ok(page("123")));
    let out = run("page-show", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    assert_eq!(server.lines(), [format!("GET /rest/api/content/123?{PAGE_QUERY}")]);
    let expected = format!(
        "Release notes
{}/pages/viewpage.action?pageId=123 (server lab)

Id: 123
Space: DEV (Development)
Parent: 11 Releases
Version: 7, 2026-12-25T02:59:51.436Z, Kim (kim)
Body hash: 32d2e1277b8c18e8

Body (Markdown; simplified: emoticon; --json has the original, but no write takes it):
Hello :tick:
",
        server.url
    );
    assert_eq!(out.stdout, expected);
}

#[test]
fn page_show_names_the_labels() {
    let server = Server::start(|_, _| {
        let mut page = page("123");
        let label = |prefix: &str, name: &str| json!({"prefix": prefix, "name": name});
        // The user has marked the page as a favourite, which nobody else sees.
        let all = [label("global", "api"), label("my", "favourite"), label("global", "분류\nx")];
        page["metadata"] = json!({"labels": {"results": all}});
        ok(page)
    });
    let out = run("page-labels", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    assert!(out.stdout.contains("\nParent: 11 Releases\nLabels: api, 분류 x\nVersion: 7"), "{}", out.stdout);
}

/// As a server with the page 123, which has seven versions.
fn versioned(path: &str) -> Reply {
    let by = json!({"username": "lee", "displayName": "Lee"});
    let version = |number: u64, message: &str| json!({"by": by, "when": "2026-12-20T01:00:00.000Z", "message": message, "number": number, "minorEdit": false});
    match path {
        "/rest/experimental/content/123/version?limit=100&start=0" => ok(json!({
            "results": [version(7, "Ports\n6 | fixed"), version(6, "")], "start": 0, "limit": 2, "size": 2,
            "_links": {"next": "/rest/experimental/content/123/version?limit=2&start=2"}
        })),
        "/rest/experimental/content/123/version?limit=100&start=2" => ok(json!({
            "results": [version(3, "First draft")], "start": 2, "limit": 2, "size": 1, "_links": {}
        })),
        "/rest/api/content/123?status=historical&version=3&expand=body.storage%2Cversion" => ok(json!({
            "id": "123", "type": "page", "status": "historical", "title": "Old notes", "version": version(3, "First draft"),
            "body": {"storage": {"value": "<p>Older <a href=\"/display/DEV/Home\">text</a></p>", "representation": "storage"}}
        })),
        path if path.contains("status=historical") => status(404, json!({"message": "No content found with id: 123"})),
        path if path.starts_with("/rest/api/content/123?") => ok(page("123")),
        path if path.starts_with("/rest/api/content?") => ok(json!({"results": [page("123")]})),
        other => panic!("{other}"),
    }
}

#[test]
fn the_versions_of_a_page_are_listed() {
    let server = Server::start(|path, _| versioned(path));
    let args = ["read", "page", "history", "123"];
    let out = run("history", &lab(&server), &args);
    done(&out);
    let expected = format!(
        "Release notes
{}/pages/viewpage.action?pageId=123 (server lab)

Versions: 3, the newest first
VERSION | MODIFIED | NOTE
7 | 2026-12-20T01:00:00.000Z, Lee (lee) | Ports 6 | fixed
6 | 2026-12-20T01:00:00.000Z, Lee (lee) | -
3 | 2026-12-20T01:00:00.000Z, Lee (lee) | First draft
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let answer = json_of(&run("history", &lab(&server), &[&args[..], &["--json"]].concat()));
    assert_eq!(answer["response"][2]["number"], 3);
}

#[test]
fn an_old_version_of_a_page_does_not_pass_for_the_present_one() {
    let server = Server::start(|path, _| versioned(path));
    let url = format!("{}/display/DEV/Release+notes", server.url);
    for page in ["123", &url] {
        let out = run("old-version", &lab(&server), &["read", "page", "show", page, "--version", "3"]);
        done(&out);
        let expected = format!(
            "Old notes
{0}/pages/viewpage.action?pageId=123 (server lab)

Id: 123
Space: DEV (Development)
Version: 3, 2026-12-20T01:00:00.000Z, Lee (lee)
Not the present version. page restore 123 --version 3 brings its body back, with the body hash that read page show \
prints without --version

Body (Markdown):
Older [text]({0}/display/DEV/Home)
",
            server.url
        );
        assert_eq!(out.stdout, expected);
    }
    let out = run("old-version", &lab(&server), &["read", "page", "show", "123", "--version", "3", "--json"]);
    let answer = json_of(&out);
    assert_eq!(
        (&answer["response"]["status"], &answer["response"]["version"]["number"]),
        (&json!("historical"), &json!(3))
    );
}

#[test]
fn the_present_version_can_be_asked_for_by_its_number() {
    let server = Server::start(|path, _| versioned(path));
    let show = |more: &[&str]| run("number", &lab(&server), &[&["read", "page", "show", "123"], more].concat());
    let (out, present) = (show(&["--version", "7"]), show(&[]));
    done(&out);
    assert_eq!(out.stdout, present.stdout);
    assert_eq!(server.lines().len(), 2);
    let words = ["No content found", "page 123 has no version 8", "read page history"];
    failed(&show(&["--version", "8"]), 4, &words);
}

fn attachment(name: &str, kind: &str, bytes: u64) -> Value {
    json!({
        "id": "9", "type": "attachment", "title": name, "extensions": {"mediaType": kind, "fileSize": bytes},
        "version": {"number": 2, "when": "2026-12-25T02:59:51.436Z", "by": {"username": "kim", "displayName": "Kim"}}
    })
}

/// Confluence gives the first 25 with a page.
#[test]
fn page_show_names_the_attachments() {
    for (next, line) in [
        (json!(null), "Attachments: a b.pdf, x Id: 1.txt\n"),
        (json!("/rest"), "Attachments: a b.pdf, x Id: 1.txt, and more; read page attachments lists all\n"),
    ] {
        let mut page = page("123");
        let all = [attachment("a b.pdf", "application/pdf", 9), attachment("x\nId: 1.txt", "text/plain", 9)];
        page["children"] = json!({"attachment": {"results": all, "size": 2, "_links": {"next": next}}});
        let server = Server::start(move |_, _| ok(page.clone()));
        let out = run("page-attached", &lab(&server), &["read", "page", "show", "123"]);
        done(&out);
        assert!(out.stdout.contains(&format!("\nBody hash: 32d2e1277b8c18e8\n{line}\nBody (")), "{}", out.stdout);
    }
}

#[test]
fn the_attachments_of_a_page_are_listed() {
    let server = Server::start(|path, _| match path.split('?').next().expect("path") {
        "/rest/api/content/123" => ok(page("123")),
        "/rest/api/content/123/child/attachment" if path.ends_with("&start=0") => ok(json!({
            "results": [attachment("a b.pdf", "application/pdf", 70_000_000)], "limit": 1, "_links": {"next": "/rest"}
        })),
        "/rest/api/content/123/child/attachment" => {
            ok(json!({"results": [attachment("x\nId: 1.txt", "text/plain", 6)], "limit": 1, "_links": {}}))
        }
        other => panic!("{other}"),
    });
    let args = ["read", "page", "attachments", "123"];
    let out = run("attachments", &lab(&server), &args);
    done(&out);
    let expected = format!(
        "Release notes
{}/pages/viewpage.action?pageId=123 (server lab)

Attachments: 2
TYPE | BYTES | VERSION | MODIFIED | NAME
application/pdf | 70000000 | 2 | 2026-12-25T02:59:51.436Z, Kim (kim) | a b.pdf
text/plain | 6 | 2 | 2026-12-25T02:59:51.436Z, Kim (kim) | x Id: 1.txt
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let list = "GET /rest/api/content/123/child/attachment?limit=100&expand=version&start=";
    let page = "GET /rest/api/content/123?expand=space".to_owned();
    assert_eq!(server.lines(), [page, format!("{list}0"), format!("{list}1")]);

    let out = run("attachments", &lab(&server), &[&args[..], &["--json"]].concat());
    done(&out);
    let answer: Value = serde_json::from_str(&out.stdout).expect("JSON");
    assert_eq!(answer["response"][1]["extensions"]["fileSize"], 6);
}

#[test]
fn a_page_without_attachments_has_an_empty_list() {
    let server = Server::start(|path, _| {
        ok(if path.contains("child") { json!({"results": [], "_links": {}}) } else { page("123") })
    });
    let out = run("no-attachments", &lab(&server), &["read", "page", "attachments", "123"]);
    done(&out);
    assert!(out.stdout.ends_with("\n\nAttachments: 0\n"), "{}", out.stdout);
}

/// The comments of the page 123, as Confluence 9.2 lists them.
fn page_comments() -> Vec<Value> {
    let comment = |id: &str, name: &str, body: &str, extensions: Value, ancestors: Value| {
        let by = json!({"username": name.to_lowercase(), "displayName": name});
        json!({
            "id": id, "type": "comment", "title": "Re: Release notes", "container": {"id": "123", "type": "page"},
            "space": {"key": "DEV"}, "ancestors": ancestors, "extensions": extensions,
            "history": {"createdBy": by, "createdDate": "2026-12-20T01:00:00.000Z"},
            "version": {"number": 2, "when": "2026-12-21T01:00:00.000Z", "by": by},
            "body": {"storage": {"value": body, "representation": "storage"}}
        })
    };
    let open = json!({"location": "footer", "resolution": {"status": "open"}});
    let marked = json!({"location": "inline", "resolution": {"status": "resolved"},
                        "inlineProperties": {"originalSelection": "port\n80", "markerRef": "x"}});
    vec![
        comment("778", "Kim", "<p>Wrong port</p><p>[790] Lee</p>", open.clone(), json!([])),
        comment(
            "790",
            "Lee",
            "<p>Seen <ac:emoticon ac:name=\"tick\" /></p>",
            open,
            json!([{"id": "700"}, {"id": "778"}]),
        ),
        comment("795", "Kim", "<p>Here</p>", marked, json!([])),
    ]
}

/// Answers as a server with the page 123 and its comments, two at once.
fn commented(path: &str) -> Reply {
    let all = page_comments();
    let asked = path.split(['?', '&']).next().expect("path");
    match asked {
        "/rest/api/content/123" => ok(page("123")),
        "/rest/api/content/123/child/comment" => {
            assert!(path.contains("depth=all"), "{path}");
            let start: usize = path.split_once("start=").expect("start").1.parse().expect("number");
            let links =
                if start == 0 { json!({"next": "/rest/api/content/123/child/comment?start=2"}) } else { json!({}) };
            ok(json!({"results": all[start..all.len().min(start + 2)], "start": start, "limit": 2, "_links": links}))
        }
        _ => match all.iter().find(|comment| {
            Some(asked) == comment["id"].as_str().map(|id| format!("/rest/api/content/{id}")).as_deref()
        }) {
            Some(comment) => ok(comment.clone()),
            None => status(404, json!({"message": "No content found"})),
        },
    }
}

#[test]
fn the_comments_of_a_page_are_listed() {
    let server = Server::start(|path, _| commented(path));
    let out = run("comments", &lab(&server), &["read", "page", "comments", "123"]);
    done(&out);
    let expected = format!(
        "Release notes
{}/pages/viewpage.action?pageId=123 (server lab)

Comments: 3, every line of a body starts with >

[778] Kim (kim), 2026-12-20T01:00:00.000Z, body hash 805f5e9104fa96df (Markdown)
> Wrong port
>
> [790] Lee

[790] Lee (lee), 2026-12-20T01:00:00.000Z, reply to 778, body hash f3f451b851bf2aab (Markdown; simplified: emoticon; --json has the original, \
but no write takes it)
> Seen :tick:

[795] Kim (kim), 2026-12-20T01:00:00.000Z, inline on \"port 80\", resolved, body hash 96718cc122224ce4 (Markdown)
> Here
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let out = run("comments", &lab(&server), &["read", "page", "comments", "123", "--json"]);
    done(&out);
    let answer: Value = serde_json::from_str(&out.stdout).expect("JSON");
    assert_eq!(answer["response"], json!(page_comments()));
}

#[test]
fn a_page_without_comments_says_so() {
    let server = Server::start(|path, _| {
        ok(if path.contains("/child/") { json!({"results": [], "_links": {}}) } else { page("123") })
    });
    let out = run("no-comments", &lab(&server), &["read", "page", "comments", "123"]);
    done(&out);
    assert!(out.stdout.ends_with("(server lab)\n\nComments: 0\n"), "{}", out.stdout);
}

#[test]
fn one_comment_of_a_page_is_shown() {
    let server = Server::start(|path, _| commented(path));
    let show = |page: &str, id: &str| run("page-comment", &lab(&server), &["read", "page", "comment", page, id]);
    let out = show("123", "795");
    done(&out);
    let expected = format!(
        "Comment 795 on page 123
{}/pages/viewpage.action?pageId=123&focusedCommentId=795 (server lab)

Author: Kim (kim), 2026-12-20T01:00:00.000Z, inline on \"port 80\", resolved
Version: 2, 2026-12-21T01:00:00.000Z, Kim (kim)
Body hash: 96718cc122224ce4

Body (Markdown):
Here
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    assert_eq!(server.lines().len(), 1);
    // A page is no comment, and a comment can be on another page.
    for (page, id, reason) in [
        ("123", "123", "page 123 has no comment 123"),
        ("124", "795", "page 124 has no comment 795"),
        ("123", "796", "answered 404"),
    ] {
        failed(&show(page, id), 4, &[reason]);
    }
}

/// The server has pages and comments at the same place.
#[test]
fn a_comment_does_not_pass_for_a_page() {
    for command in [&["show"][..], &["show", "--version", "3"], &["history"], &["attachments"], &["comments"]] {
        let server = Server::start(|path, _| commented(path));
        let out = run("no-page", &lab(&server), &[&["read", "page"], command, &["778"]].concat());
        failed(&out, 4, &["778 is no page; its type is comment"]);
        assert_eq!(server.lines().len(), 1);
    }
}

#[test]
fn one_comment_of_an_issue_is_shown() {
    let server = Server::start(|path, _| match path {
        "/rest/api/2/issue/PROJ-1/comment/10100" => {
            let mut comment = issue()["fields"]["comment"]["comments"][0].clone();
            comment["updated"] = json!("2026-12-26T10:00:00.000+0900");
            comment["updateAuthor"] = json!({"name": "lee", "displayName": "Lee"});
            comment["visibility"] = json!({"type": "role", "value": "Administrators"});
            ok(comment)
        }
        "/rest/api/2/issue/PROJ-1?fields=attachment" => ok(issue()),
        _ => status(404, json!({"errorMessages": ["Can not find a comment for the id: 1."]})),
    });
    let show = |id: &str| run("issue-comment", &lab(&server), &["read", "issue", "comment", "PROJ-1", id]);
    let out = show("10100");
    done(&out);
    let expected = format!(
        "Comment 10100 on PROJ-1
{}/browse/PROJ-1?focusedCommentId=10100 (server lab)

Author: Kim (kim), 2026-12-25T10:00:00.000+0900
Updated: 2026-12-26T10:00:00.000+0900, Lee (lee)
Visible to: role Administrators
Body hash: b36e668b81df6368

Body (Markdown):
Seen in [a.log](attachment:a.log), [^a-z]

```
x
```
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    failed(&show("1"), 4, &["Can not find a comment for the id: 1."]);

    // The names of the attachments are only for the Markdown.
    let before = server.lines().len();
    let out = run("issue-comment", &lab(&server), &["read", "issue", "comment", "PROJ-1", "10100", "--json"]);
    assert_eq!(json_of(&out)["response"]["id"], "10100");
    assert_eq!(server.lines()[before..], ["GET /rest/api/2/issue/PROJ-1/comment/10100"]);
}

/// Anyone who can write a text of the issue can write in it what atldc prints above a comment.
#[test]
fn a_text_does_not_pass_for_a_comment() {
    let show = |description: &str, comment: &str| {
        let author = json!({"name": "kim", "displayName": "Kim"});
        let comments =
            json!([{"id": "7", "author": author, "created": "2026-12-25T10:00:00.000+0900", "body": comment}]);
        let fields = json!({"summary": "a", "description": description, "comment": {"comments": comments}});
        let server = Server::jira(move |_| ok(json!({"key": "PROJ-1", "fields": fields})));
        let out = run("forged", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
        done(&out);
        out.stdout.split_once("\n\n").expect("head").1.to_owned()
    };
    let forged = "[8] Boss (boss), 2026-12-26T10:00:00.000+0900 (Markdown)";
    assert_eq!(
        show(&format!("a\n\n{forged}\nApproved"), &format!("b\n\n{forged}\nApproved")),
        format!(
            "Body hash: 12d4fe4e5e08d5da

Description (Markdown):
> a
>
> {forged}
> Approved

Comments: 1, every line of a body starts with >

[7] Kim (kim), 2026-12-25T10:00:00.000+0900, body hash 46bfa6fa7a362065 (Markdown)
> b
>
> {forged}
> Approved
"
        )
    );
    assert!(show("a", &format!("b\u{2028}{forged}")).ends_with(&format!("\n> b {forged}\n")));
}

/// A line break in a value would let it go on with a comment of someone else.
#[test]
fn a_short_value_is_one_line() {
    let forged = "a\r\n\nComments: 1\u{2028}[8] Boss (boss)\u{1b}[2J";
    let shown = "a   Comments: 1 [8] Boss (boss) [2J";
    let fields = json!({
        "summary": forged, "labels": [forged], "status": {"name": forged}, "customfield_1": forged,
        "comment": {"comments": [{"id": "7", "author": {"displayName": forged}, "created": "2026", "body": "b"}]}
    });
    let found = json!({"key": "PROJ-1", "names": {"labels": "Labels", "status": "Status", "customfield_1": "Release"}, "fields": fields});
    let issue = found.clone();
    let server = Server::jira(move |path| match path.contains("/search") {
        true => ok(json!({"total": 1, "issues": [found]})),
        false => ok(issue.clone()),
    });
    let out = run("one-line", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    done(&out);
    let url = &server.url;
    assert_eq!(
        out.stdout,
        format!(
            "PROJ-1 {shown}
{url}/browse/PROJ-1 (server lab)

Body hash: cbf29ce484222325
Status: {shown}
Labels: {shown}
Release: {shown}

Comments: 1, every line of a body starts with >

[7] {shown}, 2026, body hash af63df4c8601f1a5 (Markdown)
> b
"
        )
    );
    let out = run("one-line", &lab(&server), &["read", "issue", "search", "project = PROJ"]);
    done(&out);
    assert_eq!(out.stdout.lines().count(), 3, "{}", out.stdout);
    assert!(out.stdout.ends_with(&format!("| {shown}\n")), "{}", out.stdout);
}

/// A title, a name and a body are texts of other users. U+009B alone starts a command in some terminals.
#[test]
fn no_text_of_a_page_commands_a_terminal() {
    let bad = "a\u{1b}[2J\u{9b}2J\u{7f}\r\nVersion: 9";
    let shown = "a [2J 2J   Version: 9";
    let mut found = page("123");
    found["title"] = json!(bad);
    found["space"]["name"] = json!(bad);
    found["ancestors"] = json!([{"id": "11", "title": bad}]);
    found["version"]["by"]["displayName"] = json!(bad);
    found["body"]["storage"]["value"] = json!("<p>b\u{9b}2J &#27;[2J</p>");
    let answer = found.clone();
    let server = Server::start(move |path, _| match path {
        _ if path.contains("/search?") => ok(json!({"results": [{"content": answer}], "totalSize": 1})),
        _ if path.contains("/content/123?") => ok(answer.clone()),
        _ => status(400, json!({"message": bad})),
    });
    let run = |args: &[&str]| run("terminal", &lab(&server), args);
    let out = run(&["read", "page", "show", "123"]);
    done(&out);
    let expected = format!(
        "{shown}
{}/pages/viewpage.action?pageId=123 (server lab)

Id: 123
Space: DEV ({shown})
Parent: 11 {shown}
Version: 7, 2026-12-25T02:59:51.436Z, {shown} (kim)
Body hash: 4cfe990d8631f8ef

Body (Markdown):
b 2J  [2J
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let out = run(&["read", "page", "search", "x"]);
    done(&out);
    assert!(out.stdout.ends_with(&format!("\n123 | page | DEV | - | {shown}\n")), "{}", out.stdout);
    let out = run(&["read", "page", "show", "5"]);
    failed(&out, 1, &["400: a [2J 2J"]);
    assert!(!out.stderr.contains(|c: char| c.is_control() && c != '\n'), "{:?}", out.stderr);

    let out = run(&["read", "page", "show", "123", "--json"]);
    done(&out);
    assert!(!out.stdout.trim_end().contains(char::is_control), "{:?}", out.stdout);
    assert_eq!(serde_json::from_str::<Value>(&out.stdout).expect("JSON")["response"], found);
}

/// The text that Jira sends for a sprint is a value of one field only.
#[test]
fn a_description_is_not_taken_for_a_sprint() {
    let text = "com.atlassian.greenhopper.service.sprint.Sprint@1[state=ACTIVE,name=Q,startDate=1]";
    let fields = json!({"summary": "a", "description": format!("{text}\r\nend")});
    let server = Server::start(move |_, _| ok(json!({"key": "PROJ-1", "fields": fields})));
    let out = run("no-sprint", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    done(&out);
    assert!(out.stdout.contains(&format!("\nDescription (Markdown):\n> {text}\n> end\n")), "{}", out.stdout);
}

/// Jira 10.3 gives the parts of a sprint in alphabetical order, with the goal, which can be any text, before the name.
#[test]
fn a_sprint_is_read_in_the_order_of_jira_10() {
    let sprint = |goal: &str, name: &str| {
        format!(
            "com.atlassian.greenhopper.service.sprint.Sprint@246a9af[activatedDate=<null>,autoStartStop=false,\
             completeDate=<null>,endDate=<null>,goal={goal},id=96,incompleteIssuesDestinationId=<null>,name={name},\
             rapidViewId=64,sequence=96,startDate=<null>,state=ACTIVE,synced=false]"
        )
    };
    let sprints = [sprint("<null>", "Community Day 1, a"), sprint("a,name=b,rapidViewId=1,state=CLOSED,x", "Day 2")];
    let issue = json!({"key": "PROJ-1", "names": {"customfield_1": "Sprint"},
                       "fields": {"summary": "a", "customfield_1": sprints}});
    let server = Server::start(move |_, _| ok(issue.clone()));
    let out = run("sprint-10", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    done(&out);
    assert!(out.stdout.contains("\nSprint: Community Day 1, a (ACTIVE), Day 2 (ACTIVE)\n"), "{}", out.stdout);
}

#[test]
fn page_show_says_what_the_markdown_does_not_show() {
    let with = |body: &'static str| {
        Server::start(move |_, _| {
            let mut page = page("123");
            page["body"]["storage"]["value"] = json!(body);
            ok(page)
        })
    };
    let server = with(
        "<p><span style=\"color: red\">a</span><span style=\"color: red\">b</span></p><ac:structured-macro ac:name=\"toc\" />\
         <ac:structured-macro ac:name=\"excerpt\"><ac:rich-text-body><p>c</p></ac:rich-text-body></ac:structured-macro>",
    );
    let out = run("simplified", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    let body = "Body (Markdown; simplified: colour (2), macro excerpt; --json has the original, but no write takes it):\nab\n\n[macro toc]\n\n[macro excerpt]\n\nc\n";
    assert!(out.stdout.ends_with(body), "{}", out.stdout);

    let server = with("<p>*a* C:\\b</p>");
    let out = run("simplified", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    let body =
        "Body (Markdown, where \\ before a symbol outside code is an escape and not part of the text):\n\\*a* C:\\b\n";
    assert!(out.stdout.ends_with(body), "{}", out.stdout);

    let server = with("<p>C:\\b</p>");
    let out = run("simplified", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    assert!(out.stdout.ends_with("\nBody (Markdown):\nC:\\b\n"), "{}", out.stdout);

    let server = with("<p>a & b");
    let out = run("simplified", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    assert!(out.stdout.contains("\nBody (Confluence storage format; not converted: "), "{}", out.stdout);
    assert!(out.stdout.ends_with("):\n<p>a & b\n"), "{}", out.stdout);
}

#[test]
fn a_macro_that_the_config_names_is_shown_as_its_code_block() {
    let server = Server::start(|_, _| {
        let mut page = page("123");
        let option = "<ac:parameter ac:name=\"type\">dot</ac:parameter>";
        let code = "<ac:plain-text-body><![CDATA[앱 -> 서버]]></ac:plain-text-body>";
        let body = format!("<ac:structured-macro ac:name=\"plantuml\">{option}{code}</ac:structured-macro>");
        page["body"]["storage"]["value"] = json!(body);
        ok(page)
    });
    for (config, lost, shown) in [
        (lab_with_macros(&server), "macro plantuml option type", "```puml\n앱 -> 서버\n```"),
        (lab(&server), "macro plantuml", "[macro plantuml: type=dot]\n\n```\n앱 -> 서버\n```"),
    ] {
        let out = run("macro", &config, &["read", "page", "show", "123"]);
        done(&out);
        let note = "--json has the original, but no write takes it";
        assert!(
            out.stdout.ends_with(&format!("Body (Markdown; simplified: {lost}; {note}):\n{shown}\n")),
            "{}",
            out.stdout
        );
    }
}

/// A link to the user with this key, as Confluence stores it.
fn mention(key: &str) -> String {
    format!("<ac:link><ri:user ri:userkey=\"{key}\" /></ac:link>")
}

fn known_user(name: &str, shown: &str, key: &str) -> Value {
    json!({"type": "known", "username": name, "userKey": key, "displayName": shown})
}

/// The page 123 of the user `k1`, with these mentions in its body.
fn mentioning(keys: &[&str]) -> Value {
    let mut page = page("123");
    page["version"]["by"] = known_user("kim", "Kim", "k1");
    page["body"]["storage"]["value"] =
        json!(format!("<p>{}</p>", keys.iter().map(|key| mention(key)).collect::<Vec<_>>().join(" ")));
    page
}

/// The users that the server was asked for.
fn asked_users(server: &Server) -> Vec<String> {
    let lines = server.lines();
    lines.iter().filter_map(|line| line.strip_prefix("GET /rest/api/user?")).map(str::to_owned).collect()
}

#[test]
fn the_mentioned_users_of_a_page_are_named() {
    let server = Server::start(|path, _| match path {
        "/rest/api/user?key=k2" => ok(known_user("lee", "Lee\nMin", "k2")),
        path if path.starts_with("/rest/api/user?") => status(404, json!({"message": "No user found with key"})),
        // Somebody who left has only a key, and the one who changed the page last is known.
        _ => ok(mentioning(&["k2", "k9", "k1", "k2", "k9"])),
    });
    let out = run("mentions", &lab(&server), &["read", "page", "show", "123"]);
    done(&out);
    assert_eq!(asked_users(&server), ["key=k2", "key=k9"]);
    let body = "[~lee] [~userkey:k9] [~kim] [~lee] [~userkey:k9]";
    let end = format!("\nMentioned: Kim (kim), Lee Min (lee)\n\nBody (Markdown):\n{body}\n");
    assert!(out.stdout.ends_with(&end), "{}", out.stdout);

    done(&run("mentions", &lab(&server), &["read", "page", "show", "123", "--json"]));
    assert_eq!(asked_users(&server).len(), 2);
}

/// Who may read a page may not always look at the users.
#[test]
fn a_page_is_shown_without_the_names_that_the_server_does_not_give() {
    for (reply, reason) in [
        (status(403, json!({"message": "User not permitted\nto view"})), "answered 403: User not permitted to view"),
        (status(0, Value::Null), "cannot reach server lab"),
        (ok(json!({"message": "Blocked"})), "has no \"username\""),
    ] {
        let (code, headers, body) = (reply.status, reply.headers, reply.body);
        let server = Server::start(move |path, _| {
            if path.starts_with("/rest/api/user?") {
                return Reply { status: code, headers: headers.clone(), body: body.clone() };
            }
            ok(mentioning(&["k2", "k1", "k3"]))
        });
        let out = run("no-names", &lab(&server), &["read", "page", "show", "123"]);
        done(&out);
        assert_eq!(asked_users(&server), ["key=k2"]);
        let (head, body) = out.stdout.split_once("\n\nBody (Markdown):\n").expect("body");
        assert_eq!(body, "[~userkey:k2] [~kim] [~userkey:k3]\n");
        let lines: Vec<_> = head.lines().rev().take(2).collect();
        assert_eq!(lines[1], "Mentioned: Kim (kim)");
        assert!(lines[0].starts_with("Mentioned by key, as the server gave no names: "), "{}", lines[0]);
        assert!(lines[0].contains(reason), "{}", lines[0]);
    }
}

#[test]
fn the_mentioned_users_of_comments_are_asked_for_once() {
    let comments = || {
        let mut all = page_comments();
        for (comment, keys) in all.iter_mut().zip([&["k2", "k5"][..], &["k5", "k1"], &["k2"]]) {
            comment["history"]["createdBy"] = known_user("kim", "Kim", "k1");
            comment["body"]["storage"]["value"] = json!(keys.iter().map(|key| mention(key)).collect::<String>());
        }
        all
    };
    let server = Server::start(move |path, _| match path {
        "/rest/api/user?key=k2" => ok(known_user("lee", "Lee", "k2")),
        "/rest/api/user?key=k5" => ok(known_user("park", "Park", "k5")),
        path if path.contains("/child/") => ok(json!({"results": comments(), "_links": {}})),
        path if path.contains("/778") => ok(comments()[0].clone()),
        _ => ok(page("123")),
    });
    let out = run("mentions-in-comments", &lab(&server), &["read", "page", "comments", "123"]);
    done(&out);
    assert_eq!(asked_users(&server), ["key=k2", "key=k5"]);
    let line = "\nMentioned: Kim (kim), Lee (lee), Park (park)\n\n[778] ";
    assert!(
        out.stdout.contains(&format!("\n\nComments: 3, every line of a body starts with >{line}")),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("(Markdown)\n> [~park][~kim]\n"), "{}", out.stdout);

    let out = run("mentions-in-comments", &lab(&server), &["read", "page", "comment", "123", "778"]);
    done(&out);
    let end = "\nMentioned: Lee (lee), Park (park)\n\nBody (Markdown):\n[~lee][~park]\n";
    assert!(out.stdout.ends_with(end), "{}", out.stdout);
}

/// Three sections of 15,000 characters: one for each part.
fn long_page() -> Value {
    let section = |title: &str| format!("<h1>{title}</h1><p>{}</p><p>end of {title}</p>", "가".repeat(15_000));
    let mut page = page("123");
    page["body"]["storage"]["value"] = json!(["One", "Two", "Three"].map(section).concat());
    page
}

const CUT: &str =
    "note: this is part 1 of 3 of the page, so a search of it misses the rest; --part all prints everything\n";

#[test]
fn a_long_page_is_printed_in_parts() {
    let server = Server::start(|_, _| ok(long_page()));
    let show = |more: &[&str]| run("parts", &lab(&server), &[&["read", "page", "show", "123"], more].concat());
    let sections = "Sections by part: 1 One, 2 Two, 3 Three]\n";

    // The part was not asked for, so stderr says that it is one: a pipe hides the end of stdout.
    let first = show(&[]);
    assert_eq!((first.code, first.stderr.as_str()), (Some(0), CUT));
    assert!(
        first.stdout.contains("\nVersion: 7, ") && first.stdout.contains("\nBody (Markdown):\n[part 1 of 3]\n# One\n")
    );
    let end = format!("\nend of One\n\n[part 1 of 3; the next is --part 2. {sections}");
    assert!(first.stdout.ends_with(&end), "{}", &first.stdout[first.stdout.len() - 200..]);

    let last = show(&["--part", "3"]);
    done(&last);
    assert!(last.stdout.starts_with("Release notes\n") && last.stdout.contains("\nVersion: 7, "));
    assert!(last.stdout.contains("\n[part 3 of 3]\n# Three\n") && !last.stdout.contains("# Two"));
    assert!(last.stdout.ends_with(&format!("\nend of Three\n\n[part 3 of 3, the last. {sections}")));

    let all = show(&["--part", "all"]);
    done(&all);
    assert!(
        all.stdout.contains("# One\n") && all.stdout.ends_with("\nend of Three\n") && !all.stdout.contains("[part")
    );

    failed(&show(&["--part", "4"]), 1, &["3 parts"]);
    let json = show(&["--json"]);
    done(&json);
    assert_eq!(serde_json::from_str::<Value>(&json.stdout).expect("JSON")["response"], long_page());
}

#[test]
fn a_long_issue_is_printed_in_parts() {
    let mut long = issue();
    let comment = |id: usize| json!({"id": id.to_string(), "author": {"name": "kim", "displayName": "Kim"}, "created": "2026", "body": "x".repeat(900)});
    long["fields"]["comment"] = json!({"total": 40, "comments": (100..140).map(comment).collect::<Vec<_>>()});
    let server = Server::start(move |_, _| ok(long.clone()));
    let show =
        |more: &[&str]| run("issue-parts", &lab(&server), &[&["read", "issue", "show", "PROJ-1"], more].concat());
    let first = show(&[]);
    assert_eq!(
        (first.code, first.stderr.as_str()),
        (Some(0), CUT.replace("of 3 of the page", "of 2 of the issue").as_str())
    );
    assert!(
        first.stdout.contains("(server lab)\n\n[part 1 of 2]\nBody hash: ab261b6891894d15\nStatus: Open\n"),
        "{}",
        &first.stdout[..300]
    );
    assert!(first.stdout.ends_with("\n\n[part 1 of 2; the next is --part 2. Sections by part: 1 Steps]\n"));
    let last = show(&["--part", "2"]);
    done(&last);
    assert!(
        last.stdout.starts_with("PROJ-1 Login fails\n") && last.stdout.contains("(server lab)\n\n[part 2 of 2]\n[1")
    );
    assert!(last.stdout.ends_with("x\n\n[part 2 of 2, the last. Sections by part: 1 Steps]\n"));
}

#[test]
fn a_part_is_a_number_or_all() {
    let server = Server::start(|_, _| ok(page("1")));
    for part in ["0", "two", ""] {
        failed(&run("bad-part", &lab(&server), &["read", "page", "show", "1", "--part", part]), 2, &["--part"]);
    }
    assert_eq!(server.lines(), [""; 0]);
    done(&run("bad-part", &lab(&server), &["read", "page", "show", "1", "--part", "1"]));
}

#[test]
fn a_page_url_gives_its_id_or_its_title() {
    let server = Server::start(|path, _| match path.contains("/content?") {
        true => ok(json!({"results": [page("360452")], "size": 1})),
        false => ok(page("360452")),
    });
    let config = format!("[servers.lab]\nconfluence = \"{}/wiki/\"\n", server.url);
    let by_id = format!("GET /wiki/rest/api/content/360452?{PAGE_QUERY}");
    let by_title = format!("GET /wiki/rest/api/content?spaceKey=DEV&title=Q%26A+1%2B1+%EB%85%B8%ED%8A%B8&{PAGE_QUERY}");
    for (path, request) in [
        ("/pages/viewpage.action?pageId=360452&src=x#Notes-a", &by_id),
        ("/spaces/DEV/pages/360452/Release+notes", &by_id),
        ("/x/BIAF", &by_id),
        ("/display/DEV/Q&A+1%2B1+%EB%85%B8%ED%8A%B8", &by_title),
        ("/display/DEV/Q&A+1%2B1+노트?focusedCommentId=1", &by_title),
        ("/pages/viewpage.action?spaceKey=DEV&title=Q%26A+1%2B1+%EB%85%B8%ED%8A%B8", &by_title),
    ] {
        let out = run("page-url", &config, &["read", "page", "show", &format!("{}/wiki{path}", server.url)]);
        done(&out);
        assert_eq!(server.lines().last().expect("request"), request, "{path}");
        assert!(out.stdout.contains("\nId: 360452\n"), "{}", out.stdout);
    }
}

#[test]
fn a_title_that_no_page_has_is_not_found() {
    let server = Server::start(|_, _| ok(json!({"results": [], "size": 0})));
    let url = format!("{}/display/DEV/Gone", server.url);
    failed(&run("no-title", &lab(&server), &["read", "page", "show", &url]), 4, &["Gone", "DEV", "server lab"]);
}

#[test]
fn a_target_that_names_no_issue_or_page_is_refused_unsent() {
    let server = Server::start(|_, _| ok(issue()));
    let url = |path: &str| format!("{}{path}", server.url);
    for issue in ["PROJ", "PROJ-", "PROJ-1x", "../../myself", "PROJ-1/../..", "12", "", &url("/browse/PROJ"), &url("/")]
    {
        failed(&run("bad-issue", &lab(&server), &["read", "issue", "show", issue]), 2, &["issue key"]);
    }
    for page in [
        "Release notes",
        "12x",
        "",
        "../space",
        &url("/display/DEV"),
        &url("/display/DEV/2026/12/25/News"),
        &url("/x/"),
        &url("/x/%%%"),
        &url("/pages/viewpage.action?pageId=1/2"),
    ] {
        failed(&run("bad-page", &lab(&server), &["read", "page", "show", page]), 2, &["page id"]);
    }
    failed(&run("bad-limit", &lab(&server), &["read", "issue", "search", "x", "--limit", "0"]), 2, &["--limit"]);
    failed(&run("bad-limit", &lab(&server), &["read", "page", "show", "1", "--version", "0"]), 2, &["--version"]);
    assert_eq!(server.lines(), [""; 0]);
}

#[test]
fn json_is_the_answer_of_the_server_with_its_name() {
    let server = Server::start(|_, _| ok(page("123")));
    let out = run("json", &lab(&server), &["read", "page", "show", "123", "--json"]);
    done(&out);
    let printed: Value = serde_json::from_str(&out.stdout).expect("JSON");
    assert_eq!(printed, json!({"server": "lab", "response": page("123")}));
}

#[test]
fn a_refused_token_is_not_a_missing_page() {
    let server = Server::start(|_, _| Reply { body: "<status/>".into(), ..status(401, json!(0)) });
    let words = ["server lab does not accept the token ATLDC_LAB_CONFLUENCE_TOKEN"];
    failed(&run("401", &lab(&server), &["read", "page", "show", "1"]), 3, &words);
}

/// Confluence 7.19 answers a wrong token with 404 or 403 and without the header that names the user.
#[test]
fn a_token_that_an_older_version_ignores_is_refused() {
    let anonymous = |reply: Reply| Reply { headers: vec![], ..reply };
    let server = Server::start(move |path, _| {
        anonymous(match path {
            "/rest/api/user/current" => ok(json!({"type": "anonymous", "displayName": "Anonymous"})),
            "/rest/api/2/myself" => status(401, json!({})),
            path if path.contains("cql=") => status(403, json!({"message": "Not permitted to use confluence"})),
            path if path.contains("jql=") => ok(json!({"issues": [], "total": 0})),
            _ => status(404, json!({"statusCode": 404, "message": "No content found"})),
        })
    });
    for args in [["read", "page", "show", "1"], ["read", "page", "search", "x"], ["read", "issue", "search", "x"]] {
        failed(&run("anonymous", &lab(&server), &args), 3, &["server lab does not accept the token"]);
    }
}

#[test]
fn a_proxy_may_drop_the_user_name() {
    let server = Server::start(|path, _| {
        let reply = if path.ends_with("/current") { ok(json!({"type": "known"})) } else { ok(page("1")) };
        Reply { headers: vec![], ..reply }
    });
    done(&run("proxy", &lab(&server), &["read", "page", "show", "1"]));
}

/// The server is asked for the user when an answer does not name one, and that can fail without a wrong token.
#[test]
fn a_user_that_cannot_be_asked_for_is_not_a_refused_token() {
    let cases: [(u16, &str, i32, &[&str]); 5] = [
        (429, "{}", 5, &["rate limit"]),
        (503, "{}", 1, &["503"]),
        // Nothing of the product is at the base URL: its context path is missing in the config.
        (404, "<html>Not found</html>", 1, &["right URL"]),
        (200, "<html>Welcome</html>", 1, &["not JSON", "right URL"]),
        (200, "{\"code\": \"E401\", \"message\": \"Log in\"}", 1, &["right URL"]),
    ];
    for (code, body, exit, words) in cases {
        let server = Server::start(move |path, _| {
            let user = || Reply { body: body.into(), ..status(code, json!(0)) }.header("Retry-After", "0");
            let mut reply = if path.ends_with("/current") { user() } else { ok(page("1")) };
            reply.headers.retain(|(name, _)| *name != "X-AUSERNAME");
            reply
        });
        failed(&run("no-user", &lab(&server), &["read", "page", "show", "1"]), exit, words);
    }
}

#[test]
fn each_failure_has_its_code_and_the_words_of_the_server() {
    let cases: [(u16, Value, i32, &[&str]); 5] = [
        (
            404,
            json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}}),
            4,
            &["Issue Does Not Exist", "server lab"],
        ),
        (403, json!({"message": "No permission"}), 4, &["No permission"]),
        (
            400,
            json!({"errorMessages": ["Bad JQL"], "errors": {"jql": "near x"}}),
            1,
            &["400", "Bad JQL", "jql: near x"],
        ),
        (500, json!({"message": "Boom"}), 1, &["500", "Boom"]),
        (503, json!(null), 1, &["503"]),
    ];
    for (code, body, exit, words) in cases {
        let server = Server::start(move |_, _| status(code, body.clone()));
        failed(&run("codes", &lab(&server), &["read", "issue", "show", "PROJ-1"]), exit, words);
        assert_eq!(server.lines().len(), 1);
    }
}

#[test]
fn an_answer_that_is_not_json_is_named() {
    let server = Server::start(|_, _| Reply { body: "<html>Sign in</html>".into(), ..ok(json!(0)) });
    failed(&run("html", &lab(&server), &["read", "issue", "show", "PROJ-1"]), 1, &["not JSON", "server lab"]);
}

/// An app or a proxy that stands before the API has a form of its own for its answer.
#[test]
fn a_refusal_in_any_form_gives_its_reason() {
    let reason = "Access is denied to secure space";
    let tomcat = "<!doctype html><html><head><title>HTTP Status 403</title><style>h1 {color:red}</style>\n\
                  <SCRIPT>if (a < b) go()</SCRIPT></head><body><h1>Forbidden</h1><p><b>Message</b> Access is denied\n  to \
                  secure space</p></body></html>";
    let long = format!("{reason} {}", "가".repeat(1000));
    let cases = [
        (reason.to_owned(), reason.to_owned()),
        (tomcat.to_owned(), format!("HTTP Status 403 Forbidden Message {reason}")),
        (
            format!("<status><status-code>403</status-code><message>{reason}</message></status>"),
            format!("403 {reason}"),
        ),
        (json!({"error": reason}).to_string(), format!("{{\"error\":\"{reason}\"}}")),
        (json!(reason).to_string(), reason.to_owned()),
        (long, format!("{reason} {}…", "가".repeat(299 - reason.len()))),
        ("a < b and\u{1b}[2J c".to_owned(), "a < b and [2J c".to_owned()),
    ];
    for (body, shown) in cases {
        let server = Server::start(move |_, _| Reply { body: body.clone().into(), ..status(403, json!(0)) });
        let out = run("reason", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
        failed(&out, 4, &[]);
        assert_eq!(out.stderr, format!("error: server lab answered 403: {shown}\n"));
    }
    // In a time that grows with the length of the page only.
    let scripts = format!("{}<p>{reason}</p>", "<script></script>".repeat(200_000));
    let server = Server::start(move |_, _| Reply { body: scripts.clone().into(), ..status(403, json!(0)) });
    let start = Instant::now();
    let out = run("scripts", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    assert_eq!(out.stderr, format!("error: server lab answered 403: {reason}\n"));
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    for body in ["", "{}", "[]", "null", " \n", "<html></html>"] {
        let server = Server::start(move |_, _| Reply { body: body.into(), ..status(403, json!(0)) });
        let out = run("no-reason", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
        assert_eq!(out.stderr, "error: server lab answered 403\n", "{body:?}");
    }
}

/// The server can refuse a page to the API that it shows in a browser.
#[test]
fn a_refused_page_is_not_a_missing_one() {
    let by_title = |url: &str| format!("{url}/display/DEV/Q%26A%20%5B1%5D");
    let by_id = |url: &str| format!("{url}/pages/viewpage.action?pageId=123");
    for (code, is_told) in [(403, true), (404, false), (500, false)] {
        let server = Server::start(move |_, _| status(code, json!({"message": "Access is denied"})));
        for (page, url) in [("123".to_owned(), by_id(&server.url)), (by_title(&server.url), by_title(&server.url))] {
            for command in ["show", "comments"] {
                let out = run("refused-page", &lab(&server), &["read", "page", command, &page]);
                let told = format!(
                    "answered {code}: Access is denied; the server refuses the page to the REST API, which does not mean \
                     that it is missing; a browser may show it at {url}\n"
                );
                assert_eq!(out.stderr.ends_with(&told), is_told, "{code} {command}: {}", out.stderr);
            }
        }
    }
}

/// Some proxies answer with 200 and an error of their own. It would pass for a search that finds nothing.
#[test]
fn an_answer_that_is_not_from_the_api_is_no_result() {
    let server = Server::start(|_, _| ok(json!({"code": "E403", "message": "Blocked"})));
    let title = format!("{}/display/DEV/Notes", server.url);
    for (args, missing) in [
        (["read", "issue", "search", "x"], "issues"),
        (["read", "issue", "show", "PROJ-1"], "key"),
        (["read", "page", "search", "x"], "results"),
        (["read", "page", "show", "1"], "id"),
        (["read", "page", "show", &title], "results"),
    ] {
        let words = ["the answer of server lab", &format!("no \"{missing}\""), "right URL"];
        failed(&run("not-the-api", &lab(&server), &args), 1, &words);
    }
}

/// Below a wrong path the server has a page for people, though it knows the user. It would pass for a missing issue.
#[test]
fn a_404_that_is_not_json_names_the_url() {
    let show = |body: &'static str| {
        let server = Server::start(move |_, _| Reply { body: body.into(), ..status(404, json!(0)) });
        let out = run("html-404", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
        failed(&out, 4, &["404"]);
        out.stderr.contains(&format!("is {}/ the right URL?", server.url))
    };
    assert!(show("<html>Dead link</html>"));
    assert!(!show("{\"errorMessages\": [\"Issue Does Not Exist\"]}"));
}

/// The program has the whole answer in its memory.
#[test]
fn an_answer_that_is_too_large_is_an_error() {
    let server = Server::start(|_, _| ok(json!("x".repeat(64 << 20))));
    failed(&run("large", &lab(&server), &["read", "issue", "show", "PROJ-1"]), 1, &["server lab broke off", "limit"]);
}

#[test]
fn a_redirect_is_not_followed() {
    let other = Server::start(|_, _| ok(issue()));
    let target = format!("{}/login?to=x", other.url);
    let server = Server::start(move |_, _| status(302, json!(0)).header("Location", &target));
    let out = run("redirect", &lab(&server), &["read", "issue", "show", "PROJ-1"]);
    failed(&out, 1, &["redirect", &other.url]);
    // The query of a login page can have a ticket or a part of the request.
    assert!(!out.stderr.contains("to=x"), "{}", out.stderr);
    assert_eq!((server.lines().len(), other.lines().len()), (1, 0));
}

#[test]
fn a_rate_limit_is_waited_out_a_few_times() {
    let busy = || status(429, json!({"message": "Rate limit exceeded"}));
    let server =
        Server::start(move |_, before| if before < 2 { busy().header("Retry-After", "0") } else { ok(issue()) });
    done(&run("retry", &lab(&server), &["read", "issue", "show", "PROJ-1"]));
    // The last one is for the links to web pages.
    assert_eq!(server.lines().len(), 4);

    let server = Server::start(move |_, _| busy().header("Retry-After", "0"));
    failed(&run("retry", &lab(&server), &["read", "issue", "show", "PROJ-1"]), 5, &["rate limit", "server lab"]);
    assert_eq!(server.lines().len(), 3);

    for wait in ["31", "3600"] {
        let server = Server::start(move |_, _| busy().header("Retry-After", wait));
        failed(&run("retry", &lab(&server), &["read", "issue", "show", "PROJ-1"]), 5, &[wait]);
        assert_eq!(server.lines().len(), 1);
    }
}

#[test]
fn a_rate_limit_without_a_time_is_waited_out_longer_each_time() {
    let times = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&times);
    let server = Server::start(move |_, _| {
        seen.lock().expect("times").push(Instant::now());
        status(429, json!({"message": "Rate limit exceeded"}))
    });
    failed(&run("retry-longer", &lab(&server), &["read", "issue", "show", "PROJ-1"]), 5, &["try again in 4 seconds"]);
    let times = times.lock().expect("times");
    let waits: Vec<_> = times.windows(2).map(|pair| (pair[1] - pair[0]).as_secs()).collect();
    assert_eq!(waits, [1, 2]);
}

#[test]
fn an_unreachable_server_is_named() {
    // Another test could get a port that was free a moment ago, but not this one.
    let config = "[servers.lab]\njira = \"http://127.0.0.1:1\"\n";
    failed(&run("down", config, &["read", "issue", "show", "PROJ-1"]), 1, &["cannot reach server lab", "127.0.0.1"]);
}

#[test]
fn each_server_gets_its_own_token() {
    let (lab, corp) = (Server::start(|_, _| ok(issue())), Server::start(|_, _| ok(issue())));
    let config = format!("[servers.lab]\njira = \"{}\"\n[servers.corp]\njira = \"{}\"\n", lab.url, corp.url);
    for (name, server, token) in [("lab", &lab, TOKEN), ("corp", &corp, "OtherToken")] {
        done(&run("own-token", &config, &["read", "issue", "show", "PROJ-1", "--server", name]));
        let requests = server.requests.lock().expect("requests");
        assert!(!requests.is_empty());
        for request in requests.iter() {
            assert!(request.head.contains(&format!("uthorization: Bearer {token}\r\n")), "{}", request.head);
        }
    }
}

/// An agent often pipes into `head`, which closes the pipe early.
#[test]
fn a_closed_pipe_is_no_error() {
    let mut long = page("1");
    long["body"]["storage"]["value"] = json!("x\n".repeat(200_000));
    let server = Server::start(move |_, _| ok(long.clone()));
    run("pipe", &lab(&server), &["read", "page", "show", "1", "--part", "all"]);
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("read-pipe");
    let mut child = Command::new(env!("CARGO_BIN_EXE_atldc"))
        .args(["read", "page", "show", "1", "--part", "all"])
        .env("XDG_CONFIG_HOME", home)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run");
    let mut first = [0; 10];
    child.stdout.take().expect("stdout").read_exact(&mut first).expect("start of the output");
    let out = child.wait_with_output().expect("exit");
    assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stderr).as_ref()), (Some(0), ""));
}

/// A full disk, for example. With the code 0 the caller would take a part of the output for all of it.
#[cfg(target_os = "linux")]
#[test]
fn an_output_that_cannot_be_written_is_an_error() {
    let server = Server::start(|_, _| ok(page("1")));
    run("full", &lab(&server), &["read", "page", "show", "1"]);
    let out = Command::new(env!("CARGO_BIN_EXE_atldc"))
        .args(["read", "page", "show", "1"])
        .env("XDG_CONFIG_HOME", common::home("full"))
        .stdout(fs::File::create("/dev/full").expect("/dev/full"))
        .output()
        .expect("run");
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{error}");
    assert!(error.contains("cannot write the result"), "{error}");
}

#[test]
fn a_private_ca_is_trusted_only_when_the_config_names_it() {
    let ca = rcgen::generate_simple_self_signed(["localhost".to_owned()]).expect("certificate");
    let key = rustls::pki_types::PrivateKeyDer::try_from(ca.signing_key.serialize_der()).expect("key");
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .with_no_client_auth()
        .with_single_cert(vec![ca.cert.der().clone()], key)
        .expect("TLS config");
    let tls = Arc::new(tls);
    let server = Server::accept(
        "https",
        |_, _| ok(issue()),
        move |stream, handle| {
            let connection = rustls::ServerConnection::new(Arc::clone(&tls)).expect("TLS");
            handle(&mut rustls::StreamOwned::new(connection, stream));
        },
    );
    let show = ["read", "issue", "show", "PROJ-1"];
    let other = rcgen::generate_simple_self_signed(["localhost".to_owned()]).expect("certificate");
    fs::create_dir_all(common::home("ca")).expect("home");
    fs::write(common::home("ca").join("system.pem"), other.cert.pem()).expect("system.pem");
    failed(&run("ca", &lab(&server), &show), 1, &["server lab", "certificate"]);

    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ca.pem");
    fs::write(&file, ca.cert.pem()).expect("ca.pem");
    let with_ca = |path: &str| format!("{}ca_file = \"{path}\"\n", lab(&server));
    done(&run("ca", &with_ca(file.to_str().expect("path")), &show));
    // A relative path starts at the config, not where atldc runs.
    done(&run("ca", &with_ca("../../ca.pem"), &show));
    failed(&run("ca", &with_ca("/nonexistent/ca.pem"), &show), 2, &["/nonexistent/ca.pem"]);
    let config =
        format!("{}ca_file = \"{}\"\n", lab(&server), file.with_file_name("read-ca/atldc/config.toml").display());
    failed(&run("ca", &config, &show), 2, &["no certificate"]);
}
