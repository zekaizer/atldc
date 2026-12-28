//! Runs the commands that change an issue without a text of it, against servers of the test's own. The answers have the
//! shape that Jira 9.12 gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

const USER: &str = "com.atlassian.jira.plugin.system.customfieldtypes:userpicker";
const SPRINT: &str = "com.pyxis.greenhopper.jira:gh-sprint";
const TEXT: &str = "com.atlassian.jira.plugin.system.customfieldtypes:textarea";

fn issue() -> Value {
    let field = |name: &str, kind: &str, allowed: Value| {
        let mut field = json!({"name": name, "schema": {"type": kind}, "operations": ["set"], "required": false});
        if !allowed.is_null() {
            field["allowedValues"] = allowed;
        }
        field
    };
    let list = |name: &str, kind: &str, allowed: Value| {
        let mut field = field(name, "array", allowed);
        field["schema"]["items"] = json!(kind);
        field["operations"] = json!(["add", "set", "remove"]);
        field
    };
    let named = |names: &[&str]| {
        let all = names.iter().enumerate().map(|(id, name)| json!({"id": (id + 1).to_string(), "name": name}));
        Value::Array(all.collect())
    };
    let options = json!([{"id": "10", "value": "Core"}, {"id": "11", "value": "Red, green"}]);
    let areas = json!([{"id": "20", "value": "Seoul", "children": [{"id": "21", "value": "Mapo"}]}]);
    let mut custom = field("Story Points", "number", Value::Null);
    custom["schema"]["custom"] = json!("com.atlassian.jira.plugin.system.customfieldtypes:float");
    let mut sprint = list("Sprint", "string", Value::Null);
    sprint["schema"]["custom"] = json!(SPRINT);
    let mut notes = field("Notes", "string", Value::Null);
    notes["schema"]["custom"] = json!(TEXT);
    let mut tester = field("Tester", "user", Value::Null);
    tester["schema"]["custom"] = json!(USER);
    let editable = json!({
        "summary": field("Summary", "string", Value::Null),
        "description": field("Description", "string", Value::Null),
        "comment": field("Comment", "comments-page", Value::Null),
        "issuelinks": list("Linked Issues", "issuelinks", Value::Null),
        "attachment": list("Attachment", "attachment", Value::Null),
        "timetracking": field("Time Tracking", "timetracking", Value::Null),
        "assignee": field("Assignee", "user", Value::Null),
        "priority": field("Priority", "priority", named(&["High", "Low"])),
        "duedate": field("Due Date", "date", Value::Null),
        "labels": list("Labels", "string", Value::Null),
        "fixVersions": list("Fix Version/s", "version", named(&["1.2", "1.3", "2,0"])),
        "components": list("Component/s", "component", named(&[])),
        "customfield_1": custom,
        "customfield_2": field("Team", "option", options.clone()),
        "customfield_3": list("Colours", "option", options),
        "customfield_4": field("Area", "option-with-child", areas),
        "customfield_5": field("Epic Link", "any", Value::Null),
        "customfield_6": sprint,
        "customfield_7": notes,
        "customfield_8": tester,
        "customfield_9": field("Twice", "string", Value::Null),
        "customfield_10": field("Twice", "string", Value::Null),
    });
    let names = editable.as_object().expect("fields").iter().map(|(id, field)| (id.clone(), field["name"].clone()));
    let mut names = Value::Object(names.collect());
    names["status"] = json!("Status");
    json!({
        "key": "PROJ-1", "names": names, "editmeta": {"fields": editable},
        "fields": {
            "summary": "Login fails", "status": {"name": "Open"},
            "assignee": {"name": "kim", "displayName": "Kim"}, "priority": {"id": "2", "name": "Low"},
            "labels": ["old", "web"], "fixVersions": [{"id": "1", "name": "1.2"}], "customfield_2": null
        }
    })
}

fn transitions() -> Value {
    let resolution = json!({"name": "Resolution", "schema": {"type": "resolution"}, "operations": ["set"], "required": true,
                            "hasDefaultValue": false, "allowedValues": [{"id": "1", "name": "Fixed"}, {"id": "2", "name": "Won't Do"}]});
    let priority = json!({"name": "Priority", "schema": {"type": "priority"}, "operations": ["set"], "required": true,
                          "hasDefaultValue": true, "allowedValues": [{"id": "1", "name": "High"}]});
    json!({"expand": "transitions", "transitions": [
        {"id": "21", "name": "Start", "to": {"name": "In Progress"}, "fields": {}},
        {"id": "31", "name": "Done", "to": {"name": "Done"}, "fields": {"resolution": resolution, "priority": priority}},
        {"id": "41", "name": "Reject", "to": {"name": "Closed"}, "fields": {}},
        {"id": "42", "name": "Give up", "to": {"name": "Closed"}, "fields": {}}
    ]})
}

fn answer(line: &str) -> Reply {
    match line {
        "GET /rest/api/2/myself" => ok(json!({"name": "kim", "displayName": "Kim"})),
        "GET /rest/api/2/user?username=lee" => ok(json!({"name": "lee", "displayName": "Lee"})),
        line if line.starts_with("GET /rest/api/2/user?") => {
            status(404, json!({"errorMessages": ["The user named 'x' does not exist"], "errors": {}}))
        }
        "GET /rest/api/2/user/search?username=Lee+Min&maxResults=10" => {
            ok(json!([{"name": "lee", "displayName": "Lee Min"}, {"name": "min2", "displayName": "Lee Min"}]))
        }
        line if line.starts_with("GET /rest/api/2/user/search?") => ok(json!([])),
        line if line.starts_with("GET /rest/api/2/issue/PROJ-1?") => ok(issue()),
        "GET /rest/api/2/issue/PROJ-1/transitions?expand=transitions.fields" => ok(transitions()),
        "POST /rest/api/2/issue/PROJ-1/transitions" | "PUT /rest/api/2/issue/PROJ-1" => {
            Reply { body: vec![], ..status(204, json!(0)) }
        }
        _ => status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})),
    }
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

fn transition(name: &str, server: &Server, grade: &str, options: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "issue", "transition", "PROJ-1", "--to"], options].concat())
}

fn edit(name: &str, server: &Server, grade: &str, options: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "issue", "edit", "PROJ-1"], options].concat())
}

/// What `options` send.
#[track_caller]
fn sent(name: &str, options: &[&str]) -> Value {
    let server = server();
    done(&edit(name, &server, "write", options));
    let requests = server.requests.lock().expect("requests");
    let put: Vec<_> = requests.iter().filter(|request| request.line.starts_with("PUT ")).collect();
    assert_eq!(put.len(), 1);
    serde_json::from_slice(&put[0].body).expect("JSON")
}

#[track_caller]
fn refused(name: &str, options: &[&str], words: &[&str]) {
    for grade in ["preview", "write"] {
        let server = server();
        failed(&edit(name, &server, grade, options), 2, words);
        assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());
    }
}

#[test]
fn a_field_gets_its_value_in_the_form_of_the_api() {
    for (at, (option, id, expected)) in [
        ("Summary=Login fails = always ", "summary", json!("Login fails = always")),
        ("assignee=lee", "assignee", json!({"name": "lee"})),
        ("Assignee=currentUser()", "assignee", json!({"name": "kim"})),
        ("Assignee=", "assignee", Value::Null),
        ("priority=high", "priority", json!({"id": "1"})),
        ("DUE DATE=2027-01-15", "duedate", json!("2027-01-15")),
        ("duedate=", "duedate", Value::Null),
        ("Story Points=2.5", "customfield_1", json!(2.5)),
        ("Story Points=3", "customfield_1", json!(3)),
        ("Team=Core", "customfield_2", json!({"id": "10"})),
        ("customfield_2=11", "customfield_2", json!({"id": "11"})),
        ("Area=Seoul", "customfield_4", json!({"id": "20"})),
        ("Area=Seoul > Mapo", "customfield_4", json!({"id": "20", "child": {"id": "21"}})),
        ("Epic Link=PROJ-9", "customfield_5", json!("PROJ-9")),
        ("Sprint=7", "customfield_6", json!(7)),
        ("Notes=**now**", "customfield_7", json!("*now*")),
        ("Tester=lee", "customfield_8", json!({"name": "lee"})),
        ("customfield_9=x", "customfield_9", json!("x")),
        ("Labels=a, b", "labels", json!(["a", "b"])),
        ("Labels=", "labels", json!([])),
        ("Fix Version/s=1.3", "fixVersions", json!([{"id": "2"}])),
        ("Fix Version/s=2,0", "fixVersions", json!([{"id": "3"}])),
        ("Colours=Core, Red, green", "customfield_3", json!([{"id": "10"}, {"id": "11"}])),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("set-{at}");
        assert_eq!(sent(&name, &["--set", option]), json!({"fields": {id: expected}}), "{option}");
    }
}

#[test]
fn a_value_is_added_or_removed_and_the_others_stay() {
    let options = ["--add", "labels=new", "--add", "Labels=x", "--remove", "Labels=old", "--set", "Priority=High"];
    let expected = json!({
        "fields": {"priority": {"id": "1"}},
        "update": {"labels": [{"add": "new"}, {"add": "x"}, {"remove": "old"}]}
    });
    assert_eq!(sent("add", &options), expected);
    let versions = ["--remove", "fixVersions=1.2", "--add", "fixVersions=1.3"];
    let expected = json!({"update": {"fixVersions": [{"add": {"id": "2"}}, {"remove": {"id": "1"}}]}});
    assert_eq!(sent("add-version", &versions), expected);
}

#[test]
fn each_change_is_shown_with_the_old_value() {
    let options = ["--set", "assignee=lee", "--set", "Team=Core", "--add", "labels=new", "--remove", "labels=old"];
    let changes = "Assignee: Kim (kim) -> Lee (lee)\nTeam: - -> Core\nLabels: old, web -> web, new\n";
    let of_server = server();
    let url = &of_server.url;
    let out = edit("shown", &of_server, "preview", &options);
    done(&out);
    let first = format!("Preview: nothing was changed. The same command with write sends this to server lab at {url}/");
    assert_eq!(out.stdout, format!("{first}\n\nChange of issue PROJ-1 Login fails\n{changes}"));
    assert!(of_server.lines().iter().all(|line| line.starts_with("GET ")));

    let out = edit("shown", &of_server, "write", &options);
    done(&out);
    let head = format!("Changed issue PROJ-1 Login fails\n{url}/browse/PROJ-1 (server lab)\n");
    assert_eq!(out.stdout, format!("{head}{changes}"));
}

#[test]
fn json_has_the_requests_and_the_answers() {
    let server = server();
    let options = ["--set", "Priority=High", "--json"];
    let body = json!({"fields": {"priority": {"id": "1"}}});
    let url = format!("{}/rest/api/2/issue/PROJ-1", server.url);
    let expected = json!({"server": "lab", "requests": [{"method": "PUT", "url": url, "body": body}]});
    assert_eq!(json_of(&edit("json", &server, "preview", &options)), expected);
    let expected = json!({"server": "lab", "changed": ["Priority: Low -> High"], "responses": [null]});
    assert_eq!(json_of(&edit("json", &server, "write", &options)), expected);
}

#[test]
fn what_cannot_be_right_is_refused_with_what_can() {
    for (at, (options, words)) in [
        (&["--set", "Assignee"][..], &["FIELD=VALUE", "Assignee="][..]),
        (&["--set", "=x"], &["FIELD=VALUE"]),
        (&[], &["--set"]),
        (&["--set", "Nope=1"], &["no field \"Nope\"", "Priority", "Fix Version/s"]),
        (&["--set", "Twice=1"], &["customfield_9", "customfield_10"]),
        (&["--set", "Priority=Urgent"], &["Priority", "\"Urgent\"", "High, Low"]),
        (&["--set", "Component/s=x"], &["Component/s", "\"x\"", "no values"]),
        (&["--set", "Area=Seoul > Jung"], &["\"Jung\"", "Mapo"]),
        (&["--set", "Story Points=many"], &["Story Points", "number"]),
        (&["--set", "Sprint=Next"], &["Sprint", "number"]),
        (&["--set", "Labels=two words"], &["Labels", "space"]),
        (&["--add", "Priority=High"], &["Priority", "one value", "--set"]),
        (&["--remove", "Labels=nope"], &["Labels", "\"nope\"", "old, web"]),
        (&["--set", "Labels=a", "--add", "Labels=b"], &["Labels", "--set"]),
        (&["--set", "Priority=High", "--set", "priority=Low"], &["Priority", "twice"]),
        (&["--set", "Status=Done"], &["issue transition"]),
        (&["--set", "Description=x"], &["issue update"]),
        (&["--set", "Linked Issues=PROJ-2"], &["issue link"]),
        (&["--set", "Attachment=a.txt"], &["issue attach"]),
        (&["--set", "Comment=x"], &["issue comment"]),
        (&["--set", "Time Tracking=3d"], &["Time Tracking", "timetracking"]),
        (&["--set", "Assignee=Lee Min"], &["\"Lee Min\"", "Lee Min (lee)", "Lee Min (min2)"]),
        (&["--set", "Assignee=nobody"], &["\"nobody\"", "no user"]),
    ]
    .into_iter()
    .enumerate()
    {
        refused(&format!("refused-{at}"), options, words);
    }
}

#[test]
fn an_issue_moves_to_a_status() {
    for (at, (options, expected, changes)) in [
        (&["in progress"][..], json!({"transition": {"id": "21"}}), "Status: Open -> In Progress\n"),
        (&["Start"], json!({"transition": {"id": "21"}}), "Status: Open -> In Progress\n"),
        (&["Give up"], json!({"transition": {"id": "42"}}), "Status: Open -> Closed\n"),
        (
            &["Done", "--set", "resolution=fixed"],
            json!({"transition": {"id": "31"}, "fields": {"resolution": {"id": "1"}}}),
            "Status: Open -> Done\nResolution: - -> Fixed\n",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (name, server) = (format!("moves-{at}"), server());
        let out = transition(&name, &server, "preview", options);
        done(&out);
        assert!(out.stdout.ends_with(&format!("\n\nChange of issue PROJ-1 Login fails\n{changes}")), "{}", out.stdout);
        assert!(server.lines().iter().all(|line| line.starts_with("GET ")));

        let out = transition(&name, &server, "write", options);
        done(&out);
        let head = format!("Changed issue PROJ-1 Login fails\n{}/browse/PROJ-1 (server lab)\n", server.url);
        assert_eq!(out.stdout, format!("{head}{changes}"));
        let requests = server.requests.lock().expect("requests");
        let posted: Vec<_> = requests.iter().filter(|request| request.line.starts_with("POST ")).collect();
        assert_eq!(posted.len(), 1);
        assert_eq!(serde_json::from_slice::<Value>(&posted[0].body).expect("JSON"), expected);
    }
}

#[test]
fn a_status_that_cannot_be_reached_is_refused_with_those_that_can() {
    let all = "In Progress (Start), Done, Closed (Reject), Closed (Give up)";
    for (at, (options, words)) in [
        (&["Nope"][..], &["issue PROJ-1 is Open", "\"Nope\"", all][..]),
        (&["Closed"], &["Closed", "Reject, Give up"]),
        (&["Done"], &["Done", "needs", "--set \"Resolution=", "Fixed, Won't Do"]),
        (&["Done", "--set", "Resolution="], &["needs", "Resolution"]),
        (&["Done", "--set", "resolution=x"], &["Resolution", "\"x\"", "Fixed, Won't Do"]),
        (&["Start", "--set", "Summary=x"], &["the transition Start", "Summary", "takes no field"]),
    ]
    .into_iter()
    .enumerate()
    {
        for grade in ["preview", "write"] {
            let server = server();
            failed(&transition(&format!("unreachable-{at}"), &server, grade, options), 2, words);
            assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());
        }
    }
}
