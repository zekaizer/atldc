//! Runs `issue create` with fields by their names, against servers of the test's own. The answers have the shape that
//! Jira 9.12 gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, file, json_of, lab, ok, run, status};

/// The fields of a new issue. A bug needs a cause, a sub-task its parent, and a report a description.
fn fields(kind: &str) -> Value {
    let field = |id: &str, name: &str, kind: &str, required: bool| json!({"fieldId": id, "name": name, "required": required, "hasDefaultValue": false, "schema": {"type": kind}, "operations": ["set"]});
    let mut priority = field("priority", "Priority", "priority", true);
    priority["hasDefaultValue"] = json!(true);
    priority["allowedValues"] = json!([{"id": "1", "name": "High"}, {"id": "2", "name": "Low"}]);
    let mut labels = field("labels", "Labels", "array", false);
    labels["schema"]["items"] = json!("string");
    let mut all = vec![
        field("summary", "Summary", "string", true),
        field("issuetype", "Issue Type", "issuetype", true),
        field("project", "Project", "project", true),
        // Jira takes the user for it, and does not say so.
        field("reporter", "Reporter", "user", true),
        field("description", "Description", "string", kind == "Report"),
        field("issuelinks", "Linked Issues", "array", false),
        field("customfield_2", "Epic Link", "any", false),
        field("customfield_3", "Checklist", "checklist", false),
        // A server can have the names in another language.
        field("duedate", "기한", "date", false),
        priority,
        labels,
    ];
    let mut sprint = field("customfield_4", "Sprint", "array", false);
    sprint["schema"]["custom"] = json!("com.pyxis.greenhopper.jira:gh-sprint");
    all.push(sprint);
    let mut notes = field("customfield_5", "Notes", "string", false);
    notes["schema"]["custom"] = json!("com.atlassian.jira.plugin.system.customfieldtypes:textarea");
    all.push(notes);
    if kind == "Bug" {
        let mut cause = field("customfield_1", "Root cause", "option", true);
        cause["allowedValues"] = json!([{"id": "7", "value": "Code"}, {"id": "8", "value": "Config"}]);
        all.push(cause);
    }
    if kind == "Sub-task" {
        all.push(field("parent", "Parent", "issuelink", true));
    }
    Value::Array(all)
}

fn answer(line: &str) -> Reply {
    let list = |values: Value| ok(json!({"startAt": 0, "maxResults": 50, "isLast": true, "values": values}));
    let kinds = ["Bug", "Sub-task", "Report"];
    match line {
        "GET /rest/api/2/myself" => ok(json!({"name": "kim", "displayName": "Kim"})),
        "GET /rest/api/2/issue/createmeta/OPS/issuetypes?startAt=0" => {
            list(kinds.iter().enumerate().map(|(id, name)| json!({"id": id.to_string(), "name": name})).collect())
        }
        "POST /rest/api/2/issue" => status(201, json!({"id": "10023", "key": "OPS-24"})),
        "GET /rest/agile/1.0/board?projectKeyOrId=OPS&type=scrum&startAt=0" => list(json!([{"id": 1, "name": "Team"}])),
        "GET /rest/agile/1.0/board/1/sprint?state=active%2Cfuture&startAt=0" => {
            list(json!([{"id": 7, "state": "future", "name": "Sprint 2", "originBoardId": 1}]))
        }
        line => {
            let id = line.strip_prefix("GET /rest/api/2/issue/createmeta/OPS/issuetypes/").expect("fields");
            let id: usize = id.strip_suffix("?startAt=0").expect("start").parse().expect("type");
            list(fields(kinds[id]))
        }
    }
}

fn create(name: &str, server: &Server, grade: &str, kind: &str, options: &[&str]) -> Out {
    let args = [grade, "issue", "create", "--project", "OPS", "--title", "Login fails", "--type", kind];
    run(name, &lab(server), &[&args[..], options].concat())
}

/// Checks that `options` make an issue with `more` fields, and that the preview shows `lines` and makes none.
#[track_caller]
fn created(name: &str, kind: &str, options: &[&str], more: Value, lines: &str) {
    let server = Server::by_line(|line, _| answer(line));
    let out = create(name, &server, "preview", kind, options);
    done(&out);
    let about = format!("\n\nNew issue\nProject: OPS\nType: {kind}\nTitle: Login fails\n{lines}");
    assert!(out.stdout.ends_with(&about), "{}", out.stdout);
    let found = json_of(&create(name, &server, "preview", kind, &[options, &["--json"]].concat()));
    assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());

    let out = create(name, &server, "write", kind, options);
    done(&out);
    assert_eq!(out.stdout, format!("Created issue OPS-24 Login fails\n{}/browse/OPS-24 (server lab)\n", server.url));
    let mut expected = json!({"project": {"key": "OPS"}, "issuetype": {"name": kind}, "summary": "Login fails"});
    expected.as_object_mut().expect("fields").extend(more.as_object().expect("fields").clone());
    let expected = json!({"fields": expected});
    let requests = server.requests.lock().expect("requests");
    let last = requests.last().expect("request");
    assert_eq!(serde_json::from_slice::<Value>(&last.body).expect("JSON"), expected);
    assert_eq!(found["request"]["body"], expected);
}

#[track_caller]
fn refused(name: &str, kind: &str, options: &[&str], code: i32, words: &[&str]) -> String {
    for grade in ["preview", "write"] {
        let server = Server::by_line(|line, _| answer(line));
        failed(&create(name, &server, grade, kind, options), code, words);
        assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());
    }
    create(name, &Server::by_line(|line, _| answer(line)), "preview", kind, options).stderr
}

#[test]
fn a_new_issue_gets_fields_by_their_names() {
    let options = ["--set", "root cause=code", "--set", "Labels=a, b", "--set", "Epic Link=OPS-5"];
    let more = json!({"customfield_1": {"id": "7"}, "labels": ["a", "b"], "customfield_2": "OPS-5"});
    created("named", "Bug", &options, more, "Root cause: Code\nLabels: a, b\nEpic Link: OPS-5\n");

    let options = ["--set", "Sprint=sprint 2", "--set", "Root cause=Code"];
    let more = json!({"customfield_1": {"id": "7"}, "customfield_4": 7});
    created("sprint", "Bug", &options, more, "Sprint: Sprint 2 (FUTURE)\nRoot cause: Code\n");

    let options = ["--set", "Due Date=2027-01-31", "--set", "Root cause=Code"];
    let more = json!({"customfield_1": {"id": "7"}, "duedate": "2027-01-31"});
    created("korean", "Bug", &options, more, "기한: 2027-01-31\nRoot cause: Code\n");
}

#[test]
fn fields_by_name_go_with_all_other_options() {
    let more = file("more", r#"{"customfield_1": {"id": "8"}}"#);
    let body = file("body", "**now**");
    let options = ["--fields-file", &more, "--body-file", &body, "--set", "Priority=High"];
    let fields = json!({"customfield_1": {"id": "8"}, "priority": {"id": "1"}, "description": "*now*"});
    let lines = "customfield_1: {\"id\":\"8\"}\nPriority: High\n\nDescription (Jira wiki markup):\n*now*\n";
    created("file", "Bug", &options, fields, lines);

    let fields = json!({"parent": {"key": "OPS-7"}, "labels": ["a"]});
    let options = ["--parent", "OPS-7", "--set", "Labels=a"];
    created("parent", "Sub-task", &options, fields, "Parent: OPS-7\nLabels: a\n");
}

#[test]
fn what_the_texts_lose_is_named() {
    let body = file("loses-body", "<span>now</span>");
    let options = ["--body-file", &body, "--set", "Notes=<span>x</span> ![p](p.png)"];
    let lost = "<span> (2), image p.png not found or not readable";
    let call = |grade: &str, more: &[&str]| {
        let server = Server::by_line(|line, _| answer(line));
        let out = create("loses", &server, grade, "Sub-task", &[&options[..], &["--parent", "OPS-7"], more].concat());
        done(&out);
        out
    };
    let shown = call("preview", &[]).stdout;
    assert!(shown.contains("\nNotes: x p; simplified: <span>, image p.png not found or not readable\n"), "{shown}");
    assert!(shown.contains("\nDescription (Jira wiki markup; simplified: <span>):\n"), "{shown}");
    let made = call("write", &[]).stdout;
    assert!(made.ends_with(&format!("\nsimplified: {lost}\n")), "{made}");
    for grade in ["preview", "write"] {
        assert_eq!(json_of(&call(grade, &["--json"]))["simplified"], lost);
    }
}

/// Jira would name them too, but only once it was asked to make the issue.
#[test]
fn a_required_field_that_is_missing_is_named() {
    let out = refused(
        "missing",
        "Bug",
        &["--set", "Labels=a"],
        2,
        &["a new Bug in project OPS needs --set \"Root cause=...\" (Code, Config)\n"],
    );
    assert!(!out.contains("Reporter") && !out.contains("Priority"), "{out}");
    refused("missing-empty", "Bug", &["--set", "Root cause="], 2, &["needs --set \"Root cause=...\""]);
    refused(
        "missing-parent",
        "Sub-task",
        &["--set", "Labels=a"],
        2,
        &["a new Sub-task in project OPS needs --parent\n"],
    );
    refused("missing-body", "Report", &["--set", "Labels=a"], 2, &["a new Report in project OPS needs --body-file\n"]);
}

#[test]
fn a_field_that_a_new_issue_cannot_get_so_is_refused() {
    for (at, (option, words)) in [
        ("Summary=x", &["Summary is given with --title"][..]),
        ("issuetype=Bug", &["issuetype is given with --type"]),
        ("project=OPS", &["project is given with --project"]),
        ("Description=x", &["Description is given with --body-file"]),
        ("Linked Issues=OPS-1", &["issue link"]),
        ("Checklist=x", &["Checklist, which is a checklist; --fields-file takes the form of the REST API for it"]),
        ("Priority=Urgent", &["Priority has no value \"Urgent\"", "High, Low"]),
        ("Nope=x", &["a new Bug in project OPS takes no field \"Nope\"; it takes: Checklist, Epic Link, Labels, Notes, Priority, Reporter, Root cause, Sprint, 기한\n"]),
    ]
    .into_iter()
    .enumerate()
    {
        refused(&format!("refused-{at}"), "Bug", &["--set", option], 2, words);
    }
    refused("refused-parent", "Sub-task", &["--set", "Parent=OPS-7"], 2, &["Parent is given with --parent"]);
    let more = file("twice", r#"{"labels": ["a"]}"#);
    let options = ["--fields-file", &more, "--set", "Labels=b"];
    refused("twice", "Bug", &options, 2, &["Labels is given with --set and with --fields-file"]);
    let words = ["project OPS has no issue type \"Story\"", "Bug, Sub-task, Report"];
    refused("no-type", "Story", &["--set", "Labels=b"], 4, &words);
}

/// Jira answers with 400 and gives no reason.
#[test]
fn a_project_that_is_not_there_is_named() {
    let server = Server::by_line(|_, _| status(400, json!({})));
    let words = ["server lab answered 400; asked for the issue types of project OPS"];
    failed(&create("no-project", &server, "preview", "Bug", &["--set", "Labels=a"]), 1, &words);
}
