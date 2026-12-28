//! Runs the commands that change an issue without a text of it, against servers of the test's own. The answers have the
//! shape that Jira 9.12 gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, json_of, lab, ok, run, status};

const USER: &str = "com.atlassian.jira.plugin.system.customfieldtypes:userpicker";
const SPRINT: &str = "com.pyxis.greenhopper.jira:gh-sprint";
const EPIC: &str = "com.pyxis.greenhopper.jira:gh-epic-link";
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
    let mut epic = field("Epic Link", "any", Value::Null);
    epic["schema"]["custom"] = json!(EPIC);
    let mut kind = field("Issue Type", "issuetype", named(&["Task", "Bug"]));
    kind["operations"] = json!([]);
    let mut notes = field("Notes", "string", Value::Null);
    notes["schema"]["custom"] = json!(TEXT);
    let mut tester = field("Tester", "user", Value::Null);
    tester["schema"]["custom"] = json!(USER);
    let editable = json!({
        "summary": field("Summary", "string", Value::Null),
        "issuetype": kind,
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
        "customfield_5": epic,
        "customfield_6": sprint,
        "customfield_7": notes,
        "customfield_8": tester,
        "customfield_9": field("Twice", "string", Value::Null),
        "customfield_10": field("Twice", "string", Value::Null),
    });
    let of_each = |part: &str| {
        let fields = editable.as_object().expect("fields").iter();
        Value::Object(fields.map(|(id, field)| (id.clone(), field[part].clone())).collect())
    };
    let (mut names, schema) = (of_each("name"), of_each("schema"));
    names["status"] = json!("Status");
    names["project"] = json!("Project");
    names["watches"] = json!("Watchers");
    // Apps make fields with a name that is taken. These two are not on the screen.
    names["customfield_11"] = json!("Priority");
    names["customfield_12"] = json!("Team");
    json!({
        "id": "100", "key": "PROJ-1", "names": names, "schema": schema, "editmeta": {"fields": editable},
        "fields": {
            "summary": "Login fails", "status": {"name": "Open"}, "issuetype": {"name": "Task", "subtask": false},
            "customfield_6": [sprint_text(3, "CLOSED", "Old"), sprint_text(1, "ACTIVE", "Sprint 1, a")],
            "assignee": {"name": "kim", "displayName": "Kim"}, "priority": {"id": "2", "name": "Low"},
            "watches": {"watchCount": 1, "isWatching": true}, "labels": ["old", "web"], "fixVersions": [{"id": "1", "name": "1.2"}], "customfield_2": null
        }
    })
}

/// As Jira 9.12 gives a sprint in an issue.
fn sprint_text(id: u32, state: &str, name: &str) -> String {
    let parts = format!("id={id},rapidViewId=1,state={state},name={name},startDate=<null>,goal=<null>");
    format!("com.atlassian.greenhopper.service.sprint.Sprint@1a[{parts}]")
}

/// An issue whose edit screen does not have the sprint, as in a project that had its board later.
fn issue_without_sprint() -> Value {
    let mut issue = issue();
    issue["key"] = json!("PROJ-5");
    issue["fields"]["customfield_6"] = Value::Null;
    issue["editmeta"]["fields"].as_object_mut().expect("fields").remove("customfield_6");
    issue
}

/// An issue in an epic, whose edit screen has neither the sprint nor the epic.
fn issue_without_epic() -> Value {
    let mut issue = issue_without_sprint();
    issue["key"] = json!("PROJ-6");
    issue["fields"]["customfield_5"] = json!("PROJ-8");
    issue["editmeta"]["fields"].as_object_mut().expect("fields").remove("customfield_5");
    issue
}

fn sub_task() -> Value {
    let mut issue = issue();
    issue["key"] = json!("PROJ-7");
    issue["id"] = json!("107");
    issue["names"]["parent"] = json!("Parent");
    issue["fields"]["parent"] = json!({"key": "PROJ-1", "fields": {"summary": "Login fails"}});
    issue["fields"]["issuetype"] = json!({"name": "Sub-task", "subtask": true});
    issue
}

/// What the API of the boards says to a question.
fn agile(line: &str) -> Reply {
    let sprint = |id: u32, state: &str, name: &str, board: u32| json!({"id": id, "state": state, "name": name, "originBoardId": board});
    let second = sprint(7, "future", "Sprint 2", 1);
    let all = |values: Value| ok(json!({"maxResults": 50, "startAt": 0, "isLast": true, "values": values}));
    match line {
        "GET /rest/agile/1.0/board?projectKeyOrId=PROJ&type=scrum&startAt=0" => {
            all(json!([{"id": 1, "name": "Team A"}, {"id": 2, "name": "Team B"}]))
        }
        "GET /rest/agile/1.0/board/1/sprint?state=active%2Cfuture&startAt=0" => {
            all(json!([sprint(1, "active", "Sprint 1, a", 1), second, sprint(9, "future", "Twin", 1)]))
        }
        "GET /rest/agile/1.0/board/2/sprint?state=active%2Cfuture&startAt=0" => {
            all(json!([second, sprint(10, "future", "Twin", 2), sprint(11, "future", "Guest", 5)]))
        }
        "GET /rest/agile/1.0/sprint/7" => ok(second),
        "GET /rest/agile/1.0/sprint/3" => ok(sprint(3, "closed", "Old", 1)),
        "GET /rest/agile/1.0/epic/PROJ-9" => ok(json!({"id": 109, "key": "PROJ-9", "name": "Login"})),
        _ => status(404, json!({"errorMessages": ["It does not exist"], "errors": {}})),
    }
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

fn done_without_a_word() -> Reply {
    Reply { body: vec![], ..status(204, json!(0)) }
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
        line if line.starts_with("GET /rest/api/2/issue/PROJ-5?") => ok(issue_without_sprint()),
        line if line.starts_with("GET /rest/api/2/issue/PROJ-6?") => ok(issue_without_epic()),
        line if line.starts_with("GET /rest/api/2/issue/PROJ-7?") => ok(sub_task()),
        "GET /rest/api/2/issue/PROJ-9?fields=summary" | "GET /rest/api/2/issue/proj-9?fields=summary" => {
            ok(json!({"id": "109", "key": "PROJ-9", "fields": {"summary": "Release"}}))
        }
        line if line.starts_with("GET /rest/agile/") => agile(line),
        "GET /rest/api/2/issue/PROJ-1/transitions?expand=transitions.fields"
        | "GET /rest/api/2/issue/PROJ-5/transitions?expand=transitions.fields" => ok(transitions()),
        "GET /rest/api/2/issue/PROJ-1/watchers" => {
            ok(json!({"watchCount": 1, "watchers": [{"name": "kim", "displayName": "Kim"}]}))
        }
        "POST /rest/api/2/issue/PROJ-1/watchers"
        | "DELETE /rest/api/2/issue/PROJ-1/watchers?username=kim"
        | "POST /rest/api/2/issue/PROJ-1/transitions"
        | "POST /rest/api/2/issue/PROJ-5/transitions"
        | "PUT /rest/api/2/issue/PROJ-1"
        | "PUT /rest/api/2/issue/PROJ-5"
        | "PUT /rest/api/2/issue/PROJ-6"
        | "POST /rest/agile/1.0/sprint/7/issue"
        | "POST /rest/agile/1.0/backlog/issue"
        | "POST /rest/agile/1.0/epic/PROJ-9/issue"
        | "POST /rest/agile/1.0/epic/none/issue"
        | "PUT /rest/agile/1.0/issue/rank" => done_without_a_word(),
        _ => status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})),
    }
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

/// As `server`, with the issue PROJ-1 as `change` leaves it.
fn server_with(change: impl Fn(&mut Value) + Send + 'static) -> Server {
    Server::by_line(move |line, _| {
        if !line.starts_with("GET /rest/api/2/issue/PROJ-1?") {
            return answer(line);
        }
        let mut issue = issue();
        change(&mut issue);
        ok(issue)
    })
}

fn transition(name: &str, server: &Server, grade: &str, options: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "issue", "transition", "PROJ-1", "--to"], options].concat())
}

fn edit(name: &str, server: &Server, grade: &str, options: &[&str]) -> Out {
    edit_of("PROJ-1", name, server, grade, options)
}

fn edit_of(key: &str, name: &str, server: &Server, grade: &str, options: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "issue", "edit", key], options].concat())
}

/// Every change that `server` got, with its body.
fn changes_of(server: &Server) -> Vec<(String, Value)> {
    let requests = server.requests.lock().expect("requests");
    let changes = requests.iter().filter(|request| !request.line.starts_with("GET "));
    changes.map(|request| (request.line.clone(), serde_json::from_slice(&request.body).expect("JSON"))).collect()
}

/// What `options` send.
#[track_caller]
fn sent(name: &str, options: &[&str]) -> Value {
    sent_to(&server(), name, options)
}

#[track_caller]
fn sent_to(server: &Server, name: &str, options: &[&str]) -> Value {
    done(&edit(name, server, "write", options));
    let requests = server.requests.lock().expect("requests");
    let put: Vec<_> = requests.iter().filter(|request| request.line.starts_with("PUT ")).collect();
    assert_eq!(put.len(), 1);
    serde_json::from_slice(&put[0].body).expect("JSON")
}

#[track_caller]
fn refused(name: &str, options: &[&str], words: &[&str]) {
    refused_of("PROJ-1", name, options, words);
}

#[track_caller]
fn refused_of(key: &str, name: &str, options: &[&str], words: &[&str]) {
    refused_by(&server(), key, name, options, words);
}

#[track_caller]
fn refused_by(server: &Server, key: &str, name: &str, options: &[&str], words: &[&str]) {
    for grade in ["preview", "write"] {
        failed(&edit_of(key, name, server, grade, options), 2, words);
        assert_eq!(changes_of(server), []);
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
        ("Sprint=Sprint 2", "customfield_6", json!(7)),
        ("Sprint=sprint 2 (future)", "customfield_6", json!(7)),
        ("Sprint=Sprint 1, a", "customfield_6", json!(1)),
        ("Sprint=", "customfield_6", Value::Null),
        ("Epic Link=", "customfield_5", Value::Null),
        ("Issue Type=bug", "issuetype", json!({"id": "2"})),
        ("type=Bug", "issuetype", json!({"id": "2"})),
        ("due=2027-01-15", "duedate", json!("2027-01-15")),
        ("fixVersion=1.3", "fixVersions", json!([{"id": "2"}])),
        ("Title=Login works", "summary", json!("Login works")),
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

/// Jira gives no fields then. The watchers and the sprint have rights of their own.
#[test]
fn an_issue_that_cannot_be_edited_says_so() {
    let server = || server_with(|issue| issue["editmeta"]["fields"] = json!({}));
    let words = "issue PROJ-1 takes no field \"Summary\", as this token cannot edit it: that depends on the rights of the \
                 user and on the status of the issue; it takes only: Sprint, Watchers\n";
    refused_by(&server(), "PROJ-1", "no-edit", &["--set", "Summary=x"], &[words]);
    // The API of the boards wants the right to edit for an epic.
    refused_by(&server(), "PROJ-1", "no-edit-epic", &["--set", "Epic Link=PROJ-9"], &["this token cannot edit it"]);
    let of_server = server();
    done(&edit("no-edit-but", &of_server, "write", &["--set", "Sprint=7", "--add", "Watchers=lee"]));
    let lines: Vec<_> = changes_of(&of_server).into_iter().map(|(line, _)| line).collect();
    assert_eq!(lines, ["POST /rest/agile/1.0/sprint/7/issue", "POST /rest/api/2/issue/PROJ-1/watchers"]);

    let bare = server_with(|issue| {
        issue["editmeta"]["fields"] = json!({});
        issue["names"] = json!({"summary": "Summary"});
        issue["schema"] = json!({});
    });
    refused_by(&bare, "PROJ-1", "no-edit-bare", &["--set", "Summary=x"], &["and on the status of the issue\n"]);
}

/// A text of several lines is Markdown, and the wiki markup of Jira cannot hold all of it.
#[test]
fn what_a_text_loses_is_named() {
    let notes = &["--set", "Notes=see ![p](p.png) <span>x</span>", "--set", "Priority=High"][..];
    let lost = "<span>, image p.png not found or not readable";
    let lines = [format!("Notes: - -> see p x; simplified: {lost}"), "Priority: Low -> High".to_owned()];
    for grade in ["preview", "write"] {
        let out = edit("loses", &server(), grade, notes);
        done(&out);
        assert!(out.stdout.ends_with(&format!("\n{}\n", lines.join("\n"))), "{}", out.stdout);
    }
    let json = [notes, &["--json"]].concat();
    let preview = json_of(&edit("loses", &server(), "preview", &json));
    assert_eq!(preview["requests"][0]["simplified"], lost);
    let server = server();
    assert_eq!(json_of(&edit("loses", &server, "write", &json))["changed"], json!(lines));
    let body = json!({"fields": {"customfield_7": "see p x", "priority": {"id": "1"}}});
    assert_eq!(changes_of(&server), [("PUT /rest/api/2/issue/PROJ-1".to_owned(), body)]);

    let server = Server::by_line(|line, _| {
        if !line.contains("/transitions?") {
            return answer(line);
        }
        let notes = json!({"name": "Notes", "schema": {"type": "string", "custom": TEXT}, "operations": ["set"]});
        ok(
            json!({"transitions": [{"id": "5", "name": "Done", "to": {"name": "Done"}, "fields": {"customfield_7": notes}}]}),
        )
    });
    let out = transition("loses-moving", &server, "preview", &["Done", "--set", "Notes=<span>x</span>", "--json"]);
    assert_eq!(json_of(&out)["requests"][0]["simplified"], "<span>");
}

/// Else the output would show something other than what is sent.
#[test]
fn an_option_that_can_mean_two_things_is_refused() {
    let of = |labels: Value| server_with(move |issue| issue["fields"]["labels"] = labels.clone());
    let empty = "Labels takes no empty value; --set \"Labels=\" empties it\n";
    for (at, (options, words)) in [
        (
            &["--set", "Labels=-"][..],
            "Labels takes no \"-\", which stands for an empty field; --set \"Labels=\" empties it\n",
        ),
        (
            &["--set", "Summary=-"],
            "Summary takes no \"-\", which stands for an empty field; --set \"Summary=\" empties it\n",
        ),
        (&["--set", "Notes=-"], "--set \"Notes=\" empties it\n"),
        (
            &["--set", "Notes=<!-- later -->"],
            "Notes takes no text of which the conversion leaves nothing; --set \"Notes=\" empties it\n",
        ),
        (&["--add", "Labels=-"], "--set \"Labels=\" empties it\n"),
        (&["--add", "Watchers=-"], "Watchers takes no \"-\", which stands for an empty field\n"),
        (&["--set", "Labels=a, b,"], empty),
        (&["--set", "Labels=,"], empty),
        (&["--add", "Labels=a,,b"], empty),
        (&["--add", "Labels="], empty),
        (&["--remove", "Labels="], empty),
        (&["--remove", "Labels=old,"], empty),
        (&["--remove", "Watchers="], "Watchers takes no empty value\n"),
        (&["--add", "Labels=new, old", "--remove", "Labels=old"], "Labels is to get \"old\" and to lose it\n"),
        (
            &["--add", "Watchers=currentUser()", "--remove", "Watchers=kim"],
            "Watchers is to get \"Kim (kim)\" and to lose it\n",
        ),
        (&["--remove", "Labels=-"], "Labels of issue PROJ-1 does not have \"-\"; it has: old, web\n"),
    ]
    .into_iter()
    .enumerate()
    {
        refused(&format!("two-things-{at}"), options, &[words]);
    }
    let sent = sent_to(&of(json!(["-", "web"])), "remove-dash", &["--remove", "Labels=-"]);
    assert_eq!(sent, json!({"update": {"labels": [{"remove": "-"}]}}));
}

/// As on a server in Korean.
fn translate(issue: &mut Value) {
    let levels = json!([{"id": "1", "name": "Staff"}]);
    issue["editmeta"]["fields"]["security"] =
        json!({"schema": {"type": "securitylevel"}, "operations": ["set"], "allowedValues": levels});
    issue["editmeta"]["fields"]["versions"] = issue["editmeta"]["fields"]["fixVersions"].clone();
    let names = [
        ("duedate", "기한"),
        ("issuetype", "이슈 유형"),
        ("fixVersions", "수정 버전"),
        ("versions", "영향을 받는 버전"),
        ("components", "구성 요소"),
        ("watches", "지켜보는 사람"),
        ("customfield_5", "에픽 링크"),
        ("customfield_6", "스프린트"),
        ("security", "보안 수준"),
    ];
    for (id, name) in names {
        issue["names"][id] = json!(name);
        if !issue["editmeta"]["fields"][id].is_null() {
            issue["editmeta"]["fields"][id]["name"] = json!(name);
        }
    }
}

/// The help and JQL have the English names.
#[test]
fn a_field_has_the_same_names_in_every_language() {
    let expected = [
        ("Sprint=7", "customfield_6", json!(7)),
        ("스프린트=7", "customfield_6", json!(7)),
        ("epic link=PROJ-9", "customfield_5", json!("PROJ-9")),
        ("cf[1]=3", "customfield_1", json!(3)),
        ("level=Staff", "security", json!({"id": "1"})),
        ("Due Date=2027-01-31", "duedate", json!("2027-01-31")),
        ("issue type=Bug", "issuetype", json!({"id": "2"})),
        ("Fix Version/s=1.3", "fixVersions", json!([{"id": "2"}])),
        ("Affects Version/s=1.3", "versions", json!([{"id": "2"}])),
        ("Component/s=", "components", json!([])),
    ];
    for (at, (option, id, value)) in expected.into_iter().enumerate() {
        let sent = sent_to(&server_with(translate), &format!("korean-{at}"), &["--set", option]);
        assert_eq!(sent, json!({"fields": {id: value}}), "{option}");
    }
    for (at, name) in ["Watchers", "watcher", "지켜보는 사람", "watches"].into_iter().enumerate() {
        let server = server_with(translate);
        let out = edit(&format!("korean-watchers-{at}"), &server, "write", &["--add", &format!("{name}=lee")]);
        done(&out);
        assert!(out.stdout.ends_with("\n지켜보는 사람: Kim (kim) -> Kim (kim), Lee (lee)\n"), "{}", out.stdout);
        assert_eq!(changes_of(&server), [("POST /rest/api/2/issue/PROJ-1/watchers".to_owned(), json!("lee"))]);
    }
    // The own name of another field is nearer.
    let taken = server_with(|issue| {
        translate(issue);
        issue["editmeta"]["fields"]["customfield_9"]["name"] = json!("Sprint");
        issue["editmeta"]["fields"]["customfield_10"]["name"] = json!("Due Date");
    });
    let options = ["--set", "Sprint=x", "--set", "Due Date=y"];
    let expected = json!({"fields": {"customfield_9": "x", "customfield_10": "y"}});
    assert_eq!(sent_to(&taken, "korean-taken", &options), expected);

    let of_transition = Server::by_line(|line, _| {
        let mut found = transitions();
        found["transitions"][0]["fields"]["duedate"] =
            json!({"name": "기한", "schema": {"type": "date"}, "operations": ["set"], "required": false});
        if line.contains("/transitions?") { ok(found) } else { answer(line) }
    });
    done(&transition("korean-way", &of_transition, "write", &["Start", "--set", "Due Date=2027-01-31"]));
    let expected = json!({"fields": {"duedate": "2027-01-31"}, "transition": {"id": "21"}});
    assert_eq!(changes_of(&of_transition)[0].1, expected);

    let server = Server::by_line(|line, _| {
        let mut issue = issue();
        translate(&mut issue);
        match line {
            "GET /rest/api/2/issue/PROJ-1/remotelink" => ok(json!([])),
            line if line.starts_with("GET /rest/api/2/issue/PROJ-1?") => ok(issue),
            line => answer(line),
        }
    });
    let out = run(
        "korean-read",
        &lab(&server),
        &["read", "issue", "show", "PROJ-1", "--fields", "Sprint,watcher,cf[2],Fix Version/s"],
    );
    done(&out);
    let shown = "\nTeam: -\n수정 버전: 1.2\n스프린트: Old (CLOSED), Sprint 1, a (ACTIVE)\n지켜보는 사람: Kim (kim)\n";
    assert!(out.stdout.contains(shown), "{}", out.stdout);
}

/// Apps make fields with a name that Jira has too.
#[test]
fn of_fields_with_one_name_that_on_the_screen_is_meant() {
    let server = || {
        server_with(|issue| {
            let text = |name: &str| json!({"name": name, "schema": {"type": "string"}, "operations": ["set"]});
            let fields = issue["editmeta"]["fields"].as_object_mut().expect("fields");
            fields.remove("priority");
            fields.insert("customfield_11".to_owned(), text("Priority"));
            fields.insert("customfield_14".to_owned(), text("Status"));
        })
    };
    for (at, (option, id)) in [
        ("Priority=x", "customfield_11"),
        ("customfield_14=x", "customfield_14"),
        ("Twice (id customfield_9)=x", "customfield_9"),
    ]
    .into_iter()
    .enumerate()
    {
        let sent = sent_to(&server(), &format!("on-screen-{at}"), &["--set", option]);
        assert_eq!(sent, json!({"fields": {id: "x"}}), "{option}");
    }
    let all = "Priority, Sprint, Status, Story Points, Summary, Team, Tester, Time Tracking, \
               Twice (id customfield_10), Twice (id customfield_9), Watchers\n";
    for (at, (option, words)) in [
        ("priority=High", &["takes no field \"priority\"; it takes: ", all][..]),
        ("Status=Done", &["several fields have the name \"Status\"; give the id: customfield_14, status\n"]),
        ("status=Done", &["issue transition"]),
    ]
    .into_iter()
    .enumerate()
    {
        refused_by(&server(), "PROJ-1", &format!("off-screen-{at}"), &["--set", option], words);
    }
}

/// The field need not offer it any more, and a label can have a comma.
#[test]
fn what_the_issue_has_can_be_removed() {
    let server = || {
        server_with(|issue| {
            issue["fields"]["labels"] = json!(["beginner,", "web", "New"]);
            issue["fields"]["fixVersions"] = json!([{"id": "7", "name": "0.9"}, {"id": "1", "name": "1.2"}]);
            let reviewers = json!({"name": "Reviewers", "schema": {"type": "array", "items": "user"}, "operations": ["add", "set", "remove"]});
            issue["editmeta"]["fields"]["customfield_13"] = reviewers;
            issue["fields"]["customfield_13"] =
                json!([{"name": "kim", "displayName": "Kim"}, {"name": "gone", "displayName": "Lee, Jr."}]);
        })
    };
    for (at, (option, id, expected)) in [
        ("Labels=beginner,", "labels", json!([{"remove": "beginner,"}])),
        ("Labels=beginner,, new", "labels", json!([{"remove": "beginner,"}, {"remove": "New"}])),
        ("fixVersion=0.9", "fixVersions", json!([{"remove": {"id": "7"}}])),
        ("fixVersion=7, 1.2", "fixVersions", json!([{"remove": {"id": "7"}}, {"remove": {"id": "1"}}])),
        ("Reviewers=currentUser()", "customfield_13", json!([{"remove": {"name": "kim"}}])),
        (
            "Reviewers=Lee, Jr. (gone), kim",
            "customfield_13",
            json!([{"remove": {"name": "gone"}}, {"remove": {"name": "kim"}}]),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let sent = sent_to(&server(), &format!("remove-{at}"), &["--remove", option]);
        assert_eq!(sent, json!({"update": {id: expected}}), "{option}");
    }
    for (name, option, words) in [
        ("not-there", "fixVersion=1.3", "Fix Version/s of issue PROJ-1 does not have \"1.3\"; it has: 0.9, 1.2\n"),
        ("not-known", "fixVersion=5", "Fix Version/s of issue PROJ-1 does not have \"5\"; it has: 0.9, 1.2\n"),
        ("no-reviewer", "Reviewers=lee", "does not have \"Lee (lee)\"; it has: Kim (kim), Lee, Jr. (gone)\n"),
    ] {
        refused_by(&server(), "PROJ-1", name, &["--remove", option], &[words]);
    }
}

/// `read` and the refusals show a user as `NAME (username)`, and the name can have a comma.
#[test]
fn a_user_is_given_as_read_shows_one() {
    let server = || {
        Server::by_line(|line, _| match line {
            "GET /rest/api/2/user?username=gone" => ok(json!({"name": "gone", "displayName": "Lee, Jr."})),
            "GET /rest/api/2/user?username=x" => ok(json!({"name": "x", "displayName": "X"})),
            // A user name can have this form too.
            "GET /rest/api/2/user?username=X+%28x%29" => ok(json!({"name": "X (x)", "displayName": "Other"})),
            line if line.starts_with("GET /rest/api/2/issue/PROJ-1?") => {
                let mut issue = issue();
                let mut reviewers = issue["editmeta"]["fields"]["labels"].clone();
                reviewers["name"] = json!("Reviewers");
                reviewers["schema"] = json!({"type": "array", "items": "user", "custom": "multiuserpicker"});
                issue["editmeta"]["fields"]["customfield_13"] = reviewers;
                ok(issue)
            }
            line => answer(line),
        })
    };
    let users = |names: &[&str]| json!(names.iter().map(|name| json!({"name": name})).collect::<Vec<_>>());
    for (at, (option, id, expected)) in [
        ("Assignee=Lee (lee)", "assignee", json!({"name": "lee"})),
        ("Assignee=lee (lee)", "assignee", json!({"name": "lee"})),
        ("Assignee=Lee, Jr. (gone)", "assignee", json!({"name": "gone"})),
        ("Assignee=X (x)", "assignee", json!({"name": "X (x)"})),
        ("Tester=Lee (lee)", "customfield_8", json!({"name": "lee"})),
        ("Reviewers=Lee (lee), X (x)", "customfield_13", users(&["lee", "X (x)"])),
        ("Reviewers=x, Lee, Jr. (gone), Lee (lee)", "customfield_13", users(&["x", "gone", "lee"])),
    ]
    .into_iter()
    .enumerate()
    {
        let sent = sent_to(&server(), &format!("shown-user-{at}"), &["--set", option]);
        assert_eq!(sent, json!({"fields": {id: expected}}), "{option}");
    }
    let of_server = server();
    done(&edit("shown-watcher", &of_server, "write", &["--add", "Watchers=Lee (lee)"]));
    assert_eq!(changes_of(&of_server), [("POST /rest/api/2/issue/PROJ-1/watchers".to_owned(), json!("lee"))]);

    let other = "there is no user \"Lee Min (lee)\"; the name in brackets is that of Lee (lee)\n";
    refused_by(&server(), "PROJ-1", "shown-other", &["--set", "Assignee=Lee Min (lee)"], &[other]);
    refused_by(&server(), "PROJ-1", "shown-others", &["--add", "Watchers=x, Lee Min (lee)"], &[other]);
    let nobody = "there is no user \"Lee (nobody)\"\n";
    refused_by(&server(), "PROJ-1", "shown-nobody", &["--set", "Assignee=Lee (nobody)"], &[nobody]);
    let mention = "there is no user \"Lee (lee)\"; \\[~Lee (lee)] mentions nobody";
    refused_by(&server(), "PROJ-1", "shown-mention", &["--set", "Notes=Ask [~Lee (lee)]"], &[mention]);
}

/// Jira 9.12 answers with success and keeps it, whatever the request says.
#[test]
fn an_archived_version_stays_with_the_issue() {
    let server = || {
        server_with(|issue| {
            let archived = json!({"id": "3", "name": "2,0", "archived": true});
            issue["editmeta"]["fields"]["fixVersions"]["allowedValues"][2] = archived.clone();
            issue["fields"]["fixVersions"] = json!([archived, {"id": "1", "name": "1.2", "archived": false}]);
        })
    };
    for (at, (option, new)) in
        [("fixVersion=1.3", "2,0, 1.3"), ("fixVersion=", "2,0"), ("fixVersion=1.3, 2,0", "2,0, 1.3")]
            .into_iter()
            .enumerate()
    {
        let out = edit(&format!("archived-{at}"), &server(), "write", &["--set", option]);
        done(&out);
        assert!(out.stdout.ends_with(&format!("\nFix Version/s: 2,0, 1.2 -> {new}\n")), "{}", out.stdout);
    }
    let words = "Fix Version/s of issue PROJ-1 keeps \"2,0\", as Jira removes no archived version from an issue\n";
    refused_by(&server(), "PROJ-1", "archived-remove", &["--remove", "fixVersion=1.2, 2,0"], &[words]);
    let sent = sent_to(&server(), "archived-other", &["--remove", "fixVersion=1.2"]);
    assert_eq!(sent, json!({"update": {"fixVersions": [{"remove": {"id": "1"}}]}}));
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
    let (name, browse) = ("issue PROJ-1 Login fails", format!("{}/browse/PROJ-1", server.url));
    let changes = ["Priority: Low -> High"];
    let requests = [json!({"method": "PUT", "url": url, "body": body})];
    let expected = json!({"server": "lab", "name": name, "url": browse, "changes": changes, "requests": requests});
    assert_eq!(json_of(&edit("json", &server, "preview", &options)), expected);
    let expected = json!({"server": "lab", "name": name, "url": browse, "changed": changes, "responses": [null]});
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
        (&["--set", "Labels=two words"], &["Labels", "space"]),
        (&["--add", "Priority=High"], &["Priority", "one value", "--set"]),
        (&["--remove", "Priority=Low"], &["Priority", "one value", "--set"]),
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
        (&["--set", "Notes=Ask [~lee] or [~Lee Min]"], &["\"Lee Min\"", "Lee Min (lee)", "\\[~Lee Min]"]),
    ]
    .into_iter()
    .enumerate()
    {
        refused(&format!("refused-{at}"), options, words);
    }
}

/// A version, an option or a sprint can have a number for a name, which is the id of another one.
#[test]
fn a_name_comes_before_an_id_and_what_fits_both_is_refused() {
    let versions = || {
        server_with(|issue| {
            issue["editmeta"]["fields"]["fixVersions"]["allowedValues"] = json!([
                {"id": "3", "name": "1.0"}, {"id": "9", "name": "3"}, {"id": "4", "name": "rc"}, {"id": "5", "name": "RC"},
                {"id": "6", "name": "End "}
            ]);
        })
    };
    let options = ["1.0", "9", "3 (id 9)", "1.0 (id 3)", "rc", "RC", "End"];
    for (at, (value, id)) in options.into_iter().zip(["3", "9", "9", "3", "4", "5", "6"]).enumerate() {
        let sent = sent_to(&versions(), &format!("name-first-{at}"), &["--set", &format!("fixVersion={value}")]);
        assert_eq!(sent, json!({"fields": {"fixVersions": [{"id": id}]}}), "{value}");
    }
    for (name, value, list) in [("both", "3", "3 (id 9), 1.0 (id 3)"), ("capitals", "Rc", "rc (id 4), RC (id 5)")] {
        let words = format!("Fix Version/s has several values {value:?}; give one of: {list}\n");
        refused_by(&versions(), "PROJ-1", name, &["--set", &format!("fixVersion={value}")], &[&words]);
    }

    let sprints = || {
        Server::by_line(|line, _| match line {
            "GET /rest/agile/1.0/board/1/sprint?state=active%2Cfuture&startAt=0" => ok(json!({"values": [
                {"id": 812, "state": "future", "name": "24", "originBoardId": 1}
            ]})),
            "GET /rest/agile/1.0/sprint/24" => ok(json!({"id": 24, "state": "active", "name": "Payroll 3"})),
            line => answer(line),
        })
    };
    for (at, (value, id)) in
        [("812", 812), ("24 (FUTURE)", 812), ("Payroll 3 (ACTIVE) (id 24)", 24)].into_iter().enumerate()
    {
        let sent = sent_to(&sprints(), &format!("sprint-name-first-{at}"), &["--set", &format!("Sprint={value}")]);
        assert_eq!(sent, json!({"fields": {"customfield_6": id}}), "{value}");
    }
    let list = "Sprint has several values \"24\"; give one of: 24 (FUTURE) (id 812), board Team A; Payroll 3 (ACTIVE) (id 24)\n";
    refused_by(&sprints(), "PROJ-1", "sprint-both", &["--set", "Sprint=24"], &[list]);
}

/// A closed sprint stays with the issue, whatever follows it.
#[test]
fn a_sprint_is_shown_by_its_name_and_closed_ones_stay() {
    for (at, (option, new)) in
        [("Sprint=7", "Old (CLOSED), Sprint 2 (FUTURE)"), ("Sprint=", "Old (CLOSED)")].into_iter().enumerate()
    {
        let out = edit(&format!("sprint-shown-{at}"), &server(), "write", &["--set", option]);
        done(&out);
        let line = format!("\nSprint: Old (CLOSED), Sprint 1, a (ACTIVE) -> {new}\n");
        assert!(out.stdout.ends_with(&line), "{}", out.stdout);
    }
}

#[test]
fn a_sprint_that_is_open_or_wrong_is_refused_with_those_that_there_are() {
    let all = "Sprint 1, a (ACTIVE) (id 1), board Team A; Sprint 2 (FUTURE) (id 7), board Team A; \
               Twin (FUTURE) (id 9), board Team A; Twin (FUTURE) (id 10), board Team B; Guest (FUTURE) (id 11). \
               A sprint of any other board is given by its id\n";
    let twins = "Twin (FUTURE) (id 9), board Team A; Twin (FUTURE) (id 10), board Team B\n";
    for (at, (option, words)) in [
        ("Sprint=Next", &["Sprint has no value \"Next\"", "project PROJ", all][..]),
        ("Sprint=Twin", &["Sprint has several values \"Twin\"; give one of: ", twins]),
        ("Sprint=3", &["Old (CLOSED)", "closed"]),
        ("Sprint=999", &["no sprint with the id 999"]),
    ]
    .into_iter()
    .enumerate()
    {
        refused(&format!("sprint-refused-{at}"), &["--set", option], words);
    }
    for (name, boards) in [("no-board", json!([])), ("no-sprint", json!([{"id": 4, "name": "New"}]))] {
        let server = Server::by_line(move |line, _| match line {
            "GET /rest/agile/1.0/board?projectKeyOrId=PROJ&type=scrum&startAt=0" => ok(json!({"values": boards})),
            "GET /rest/agile/1.0/board/4/sprint?state=active%2Cfuture&startAt=0" => ok(json!({"values": []})),
            line => answer(line),
        });
        let out = edit(name, &server, "write", &["--set", "Sprint=Next"]);
        failed(&out, 2, &["no board of project PROJ has an active or future sprint", "given by its id"]);
    }
}

/// The API of the boards takes a sprint for each issue, and that of the issues only if the edit screen has it.
#[test]
fn a_sprint_that_is_not_on_the_edit_screen_goes_by_the_board() {
    let to = |name: &str, options: &[&str]| {
        let server = server();
        let out = edit_of("PROJ-5", name, &server, "write", options);
        done(&out);
        (changes_of(&server), out.stdout)
    };
    let issues = json!({"issues": ["PROJ-5"]});
    let (sent, shown) = to("board-sprint", &["--set", "Sprint=Sprint 2"]);
    assert_eq!(sent, [("POST /rest/agile/1.0/sprint/7/issue".to_owned(), issues.clone())]);
    assert!(shown.ends_with("\nSprint: - -> Sprint 2 (FUTURE)\n"), "{shown}");
    let (sent, _) = to("board-backlog", &["--set", "Sprint="]);
    assert_eq!(sent, [("POST /rest/agile/1.0/backlog/issue".to_owned(), issues.clone())]);
    let (sent, shown) = to("board-both", &["--set", "Sprint=7", "--set", "Priority=High"]);
    let put = ("PUT /rest/api/2/issue/PROJ-5".to_owned(), json!({"fields": {"priority": {"id": "1"}}}));
    assert_eq!(sent, [put, ("POST /rest/agile/1.0/sprint/7/issue".to_owned(), issues)]);
    assert!(shown.ends_with("\nPriority: Low -> High\nSprint: - -> Sprint 2 (FUTURE)\n"), "{shown}");

    let server = Server::by_line(|line, _| match line {
        "POST /rest/agile/1.0/sprint/7/issue" => status(403, json!({"errorMessages": ["No"], "errors": {}})),
        line => answer(line),
    });
    let out = edit_of("PROJ-5", "board-fails", &server, "write", &["--set", "Sprint=7", "--set", "Priority=High"]);
    failed(&out, 4, &["changed: Priority: Low -> High; not changed: Sprint: - -> Sprint 2 (FUTURE)"]);
}

/// As with the sprint.
#[test]
fn an_epic_that_is_not_on_the_edit_screen_goes_by_the_board() {
    let post = |place: &str| (format!("POST /rest/agile/1.0/{place}/issue"), json!({"issues": ["PROJ-6"]}));
    let put = |key: &str, fields: Value| (format!("PUT /rest/api/2/issue/{key}"), json!({"fields": fields}));
    let high = json!({"priority": {"id": "1"}});
    let both = json!({"priority": {"id": "1"}, "customfield_5": "PROJ-9"});
    let cases = [
        (&["PROJ-6"][..], &["Epic Link=PROJ-9"][..], vec![post("epic/PROJ-9")], "\nEpic Link: PROJ-8 -> PROJ-9\n"),
        (&["PROJ-6"], &["Epic Link="], vec![post("epic/none")], "\nEpic Link: PROJ-8 -> -\n"),
        (
            &["PROJ-6"],
            &["Sprint=7", "Epic Link=PROJ-9", "Priority=High"],
            vec![put("PROJ-6", high.clone()), post("epic/PROJ-9"), post("sprint/7")],
            "\nPriority: Low -> High\nEpic Link: PROJ-8 -> PROJ-9\nSprint: - -> Sprint 2 (FUTURE)\n",
        ),
        // Only one of these issues has it on its screen.
        (
            &["PROJ-1", "PROJ-6"],
            &["Epic Link=PROJ-9", "Priority=High"],
            vec![put("PROJ-1", both), put("PROJ-6", high), post("epic/PROJ-9")],
            "\nPriority: Low -> High\nEpic Link: PROJ-8 -> PROJ-9\n",
        ),
    ];
    let edit = |name: &str, server: &Server, grade: &str, keys: &[&str], options: &[&str]| {
        let options: Vec<_> = options.iter().flat_map(|option| ["--set", *option]).collect();
        run(name, &lab(server), &[&[grade, "issue", "edit"], keys, &options].concat())
    };
    for (at, (keys, options, sent, shown)) in cases.into_iter().enumerate() {
        for grade in ["preview", "write"] {
            let server = server();
            let out = edit(&format!("board-epic-{at}"), &server, grade, keys, options);
            done(&out);
            assert!(out.stdout.ends_with(shown), "{}", out.stdout);
            assert_eq!(changes_of(&server), if grade == "write" { sent.clone() } else { vec![] });
        }
    }

    let refusing = Server::by_line(|line, _| match line {
        "POST /rest/agile/1.0/epic/PROJ-9/issue" => status(400, json!({"errorMessages": ["No"], "errors": {}})),
        line => answer(line),
    });
    let options = ["Priority=High", "Epic Link=PROJ-9", "Sprint=7"];
    let out = edit("board-epic-fails", &refusing, "write", &["PROJ-1", "PROJ-6"], &options);
    let changed = "; changed: issue PROJ-1 Login fails (Priority: Low -> High, Epic Link: - -> PROJ-9, Sprint: ";
    let left = ", issue PROJ-6 Login fails (Priority: Low -> High); not changed: \
                issue PROJ-6 Login fails (Epic Link: PROJ-8 -> PROJ-9), \
                issue PROJ-6 Login fails (Sprint: - -> Sprint 2 (FUTURE))\n";
    failed(&out, 1, &["answered 400: No", changed, left]);

    refused_of("PROJ-6", "board-epic-none", &["--set", "Epic Link=PROJ-2"], &["Epic Link: PROJ-2 is no epic"]);

    // An epic is in no other one. That is known before the first change.
    let with_epic = Server::by_line(|line, _| {
        let mut issue = issue_without_epic();
        issue["names"]["customfield_7"] = json!("Epic Name");
        issue["schema"]["customfield_7"] = json!({"custom": "com.pyxis.greenhopper.jira:gh-epic-label"});
        issue["fields"]["customfield_7"] = json!("Login");
        if line.starts_with("GET /rest/api/2/issue/PROJ-6?") { ok(issue) } else { answer(line) }
    });
    let out = edit("board-epic-in-epic", &with_epic, "write", &["PROJ-1", "PROJ-6"], &["Epic Link=PROJ-9"]);
    failed(&out, 2, &["nothing was changed", "PROJ-6: Epic Link: PROJ-6 is an epic, which cannot be in another one"]);
    assert_eq!(changes_of(&with_epic), []);
    let sub_task = Server::by_line(|line, _| {
        let mut issue = sub_task();
        issue["editmeta"]["fields"].as_object_mut().expect("fields").remove("customfield_5");
        if line.starts_with("GET /rest/api/2/issue/PROJ-7?") { ok(issue) } else { answer(line) }
    });
    let words = "PROJ-7 is a sub-task and has the Epic Link of its parent PROJ-1\n";
    refused_by(&sub_task, "PROJ-7", "board-epic-sub", &["--set", "Epic Link=PROJ-9"], &[words]);
}

/// Jira itself answers with `gh.epic.error.not.found` only.
#[test]
fn an_epic_has_to_be_one() {
    refused("epic", &["--set", "Epic Link=PROJ-2"], &["Epic Link", "PROJ-2 is no epic"]);
    refused("epic-key", &["--set", "Epic Link=Login"], &["Epic Link takes the key of an epic", "\"Login\""]);
}

/// Jira takes the parent and the project with a 204 and changes neither, and has no word for most of the rest.
#[test]
fn what_jira_does_not_change_by_rest_is_refused() {
    let page = |page: &str| format!("/secure/{page}");
    let (moving, converting) = (page("MoveIssue%21default.jspa?id=100"), page("ConvertIssue.jspa?id=100"));
    refused("project", &["--set", "Project=OTHER"], &["another project", &moving, "issue create"]);
    refused("parent", &["--set", "parent=PROJ-2"], &["sub-task", &converting]);
    let other = [r#"no value "Sub-task"; it has: Task, Bug; "#, "a sub-task", &converting, "another workflow", &moving];
    refused("type", &["--set", "Issue Type=Sub-task"], &other);

    let sub = |name: &str, option: &str, words: &[&str]| refused_of("PROJ-7", name, &["--set", option], words);
    sub("sub-project", "Project=OTHER", &["PROJ-7 is a sub-task", "its parent PROJ-1"]);
    sub("sub-parent", "Parent=PROJ-2", &[&page("MoveSubTaskChooseOperation%21default.jspa?id=107")]);
    let another = page("MoveSubTaskChooseOperation%21default.jspa?id=107, or to a type of other issues at ");
    let words =
        ["PROJ-7 is a sub-task", "to another type of sub-task at ", &another, &page("ConvertSubTask.jspa?id=107\n")];
    sub("sub-type", "Issue Type=Bug", &words);
    sub("sub-sprint", "Sprint=7", &["PROJ-7 is a sub-task", "Sprint of its parent PROJ-1"]);
    sub("sub-backlog", "Sprint=", &["PROJ-7 is a sub-task", "Sprint of its parent PROJ-1"]);
    sub("sub-epic", "Epic Link=PROJ-9", &["PROJ-7 is a sub-task", "Epic Link of its parent PROJ-1"]);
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
        (&["Closed"], &["several transitions fit \"Closed\"", "Closed (Reject) (id 41), Closed (Give up) (id 42)\n"]),
        (&["Done"], &["Done", "needs", "--set \"Resolution=", "Fixed, Won't Do"]),
        (&["Done", "--set", "Resolution="], &["needs", "Resolution"]),
        (&["Done", "--set", "resolution=x"], &["Resolution", "\"x\"", "Fixed, Won't Do"]),
        (&["Start", "--set", "Resolution=Fixed"], &["error: the transition Start takes no fields\n"]),
        (
            &["Done", "--set", "Summary=x"],
            &["the transition Done takes no field \"Summary\"; it takes: Priority, Resolution\n"],
        ),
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

/// A caller copies what a refusal or `read issue show` lists, so each of these has to be taken.
#[test]
fn a_transition_is_given_as_it_is_listed() {
    let ways = [
        ("5", "Done", "Done"),
        ("6", "Done", "Done"),
        ("7", "Next", "A"),
        ("8", "Next", "B"),
        ("9", "Reject", "Closed"),
        ("10", "Closed", "Archived"),
        ("11", "Review", "Review"),
        ("12", "Skip", "Review"),
    ];
    let all = ways.map(|(id, name, to)| json!({"id": id, "name": name, "to": {"name": to}, "fields": {}}));
    let server = || {
        let found = json!({"transitions": all});
        Server::by_line(move |line, _| if line.contains("/transitions?") { ok(found.clone()) } else { answer(line) })
    };
    let listed =
        "Done (id 5), Done (id 6), A (Next), B (Next), Closed (Reject), Archived (Closed), Review, Review (Skip)";
    let several = "Closed (Reject) (id 9), Archived (Closed) (id 10)";
    let ids = ["5", "6", "7", "8", "9", "10", "11", "12", "9", "10"];
    for (at, (to, id)) in listed.split(", ").chain(several.split(", ")).zip(ids).enumerate() {
        for to in [to, id] {
            let server = server();
            done(&transition(&format!("listed-{at}"), &server, "write", &[to]));
            let sent = [("POST /rest/api/2/issue/PROJ-1/transitions".to_owned(), json!({"transition": {"id": id}}))];
            assert_eq!(changes_of(&server), sent, "{to}");
        }
    }
    let refused = [
        ("Nope", format!("it can go to: {listed}\n")),
        ("closed", format!("several transitions fit \"closed\"; give one of: {several}\n")),
        ("Next", "give one of: A (Next) (id 7), B (Next) (id 8)\n".to_owned()),
        ("Done", "give one of: Done (id 5), Done (id 6)\n".to_owned()),
    ];
    for (at, (to, list)) in refused.iter().enumerate() {
        let server = server();
        failed(&transition(&format!("not-listed-{at}"), &server, "write", &[to]), 2, &[list]);
        assert_eq!(changes_of(&server), []);
    }
}

/// Jira keeps the value of a field that the request does not have.
#[test]
fn a_transition_needs_only_what_the_issue_lacks() {
    let server = || {
        let field = |name: &str, kind: &str| json!({"name": name, "schema": {"type": kind, "items": "string"}, "operations": ["set"], "required": true, "hasDefaultValue": false});
        let fields = json!({"assignee": field("Assignee", "user"), "labels": field("Labels", "array"), "duedate": field("Due Date", "date")});
        let found = json!({"transitions": [{"id": "5", "name": "Done", "to": {"name": "Done"}, "fields": fields}]});
        Server::by_line(move |line, _| if line.contains("/transitions?") { ok(found.clone()) } else { answer(line) })
    };
    let due = &["Done", "--set", "Due Date=2027-01-15"][..];
    let of_server = server();
    done(&transition("has-it", &of_server, "write", due));
    let body = json!({"transition": {"id": "5"}, "fields": {"duedate": "2027-01-15"}});
    assert_eq!(changes_of(&of_server), [("POST /rest/api/2/issue/PROJ-1/transitions".to_owned(), body)]);

    for (name, more, missing) in [
        ("lacks-date", &["Done"][..], "Due Date"),
        ("lacks-list", &[due, &["--set", "Labels="]].concat(), "Labels"),
        ("lacks-user", &[due, &["--set", "Assignee="]].concat(), "Assignee"),
    ] {
        let server = server();
        let words = format!("error: the transition Done needs --set \"{missing}=...\"\n");
        failed(&transition(name, &server, "write", more), 2, &[&words]);
        assert_eq!(changes_of(&server), []);
    }
}

/// Runs `COMMAND` for the issues PROJ-1 and PROJ-5.
fn both(name: &str, server: &Server, grade: &str, command: &str, options: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "issue", command, "PROJ-1", "PROJ-5"], options].concat())
}

/// The first change comes after the last question.
#[track_caller]
fn asked_first(server: &Server) {
    let lines = server.lines();
    let first = lines.iter().position(|line| !line.starts_with("GET ")).expect("a change");
    let questions = lines[first..].iter().filter(|line| line.starts_with("GET /rest/") && !line.ends_with("/myself"));
    assert_eq!(questions.count(), 0, "{lines:?}");
}

#[test]
fn several_issues_are_changed_in_one_call() {
    let of_server = server();
    let url = &of_server.url;
    let options = ["--set", "Priority=High", "--set", "Sprint=Sprint 2"];
    let first =
        "Priority: Low -> High\nSprint: Old (CLOSED), Sprint 1, a (ACTIVE) -> Old (CLOSED), Sprint 2 (FUTURE)\n";
    let second = "Priority: Low -> High\nSprint: - -> Sprint 2 (FUTURE)\n";
    let out = both("both", &of_server, "preview", "edit", &options);
    done(&out);
    let head = format!("Preview: nothing was changed. The same command with write sends this to server lab at {url}/");
    let changes = format!("Change of issue PROJ-1 Login fails\n{first}\nChange of issue PROJ-5 Login fails\n{second}");
    assert_eq!(out.stdout, format!("{head}\n\n{changes}"));
    assert_eq!(changes_of(&of_server), []);
    let boards = of_server.lines().iter().filter(|line| line.contains("/rest/agile/1.0/board?")).count();
    assert_eq!(boards, 1);

    let out = both("both", &of_server, "write", "edit", &options);
    done(&out);
    let changed =
        |key: &str, lines: &str| format!("Changed issue {key} Login fails\n{url}/browse/{key} (server lab)\n{lines}");
    assert_eq!(out.stdout, format!("{}\n{}", changed("PROJ-1", first), changed("PROJ-5", second)));
    let priority = json!({"id": "1"});
    let sent = [
        ("PUT /rest/api/2/issue/PROJ-1", json!({"fields": {"priority": priority, "customfield_6": 7}})),
        ("PUT /rest/api/2/issue/PROJ-5", json!({"fields": {"priority": priority}})),
        ("POST /rest/agile/1.0/sprint/7/issue", json!({"issues": ["PROJ-5"]})),
    ];
    assert_eq!(changes_of(&of_server), sent.map(|(line, body)| (line.to_owned(), body)));
}

#[test]
fn several_issues_move_to_a_status() {
    let server = server();
    let out = both("both-move", &server, "write", "transition", &["--to", "Start"]);
    done(&out);
    let moved = json!({"transition": {"id": "21"}});
    let sent = ["PROJ-1", "PROJ-5"].map(|key| (format!("POST /rest/api/2/issue/{key}/transitions"), moved.clone()));
    assert_eq!(changes_of(&server), sent);
    asked_first(&server);
    assert_eq!(out.stdout.matches("\nStatus: Open -> In Progress\n").count(), 2, "{}", out.stdout);
}

/// PROJ-5 is at the status, with a way to `other` only.
fn server_with_one_moved(other: &'static str) -> Server {
    Server::by_line(move |line, _| match line {
        line if line.starts_with("GET /rest/api/2/issue/PROJ-5?") => {
            let mut issue = issue_without_sprint();
            issue["fields"]["status"] = json!({"name": "In Progress"});
            ok(issue)
        }
        line if line.starts_with("GET /rest/api/2/issue/PROJ-5/transitions?") => {
            ok(json!({"transitions": [{"id": "51", "name": "Next", "to": {"name": other}, "fields": {}}]}))
        }
        line => answer(line),
    })
}

#[test]
fn an_issue_that_has_the_status_already_is_no_change() {
    let call = |name: &str, server: &Server, grade: &str, options: &[&str]| {
        both(name, server, grade, "transition", &[&["--to", "in progress"], options].concat())
    };
    let first = ("POST /rest/api/2/issue/PROJ-1/transitions".to_owned(), json!({"transition": {"id": "21"}}));
    for grade in ["preview", "write"] {
        let server = server_with_one_moved("Open");
        let out = call("moved-already", &server, grade, &[]);
        done(&out);
        let name = "issue PROJ-5 Login fails, which is In Progress already";
        let shown = format!("\nStatus: Open -> In Progress\n\nNo change of {name}\n{}/browse/PROJ-5 (", server.url);
        assert!(out.stdout.contains(&shown), "{}", out.stdout);
        assert_eq!(changes_of(&server), if grade == "write" { vec![first.clone()] } else { vec![] });
        let changes = if grade == "write" { "changed" } else { "changes" };
        let found = json_of(&call("moved-already", &server_with_one_moved("Open"), grade, &["--json"]));
        assert_eq!(found["issues"][1]["name"], json!(name));
        assert_eq!(found["issues"][1][changes], json!([]));

        let server = server_with_one_moved("Open");
        let words = "PROJ-5: issue PROJ-5 is In Progress already and has no transition to it that could change fields; \
                     issue edit changes them\n";
        failed(&call("moved-set", &server, grade, &["--set", "Priority=High"]), 2, &["nothing was changed", words]);
        assert_eq!(changes_of(&server), []);
    }
    // A transition can lead back to the status.
    let server = server_with_one_moved("In Progress");
    done(&call("moved-again", &server, "write", &[]));
    let second = ("POST /rest/api/2/issue/PROJ-5/transitions".to_owned(), json!({"transition": {"id": "51"}}));
    assert_eq!(changes_of(&server), [first, second]);
}

#[test]
fn json_has_each_of_several_issues() {
    let server = server();
    let of = |key: &str| {
        let url = format!("{}/browse/{key}", server.url);
        (
            json!({"name": format!("issue {key} Login fails"), "url": url}),
            format!("{}/rest/api/2/issue/{key}", server.url),
        )
    };
    let options = ["--set", "Priority=High", "--json"];
    let issues = ["PROJ-1", "PROJ-5"].map(|key| {
        let (mut issue, url) = of(key);
        issue["changes"] = json!(["Priority: Low -> High"]);
        issue["requests"] = json!([{"method": "PUT", "url": url, "body": {"fields": {"priority": {"id": "1"}}}}]);
        issue
    });
    let expected = json!({"server": "lab", "issues": issues});
    assert_eq!(json_of(&both("both-json", &server, "preview", "edit", &options)), expected);
    let issues = ["PROJ-1", "PROJ-5"].map(|key| {
        let (mut issue, _) = of(key);
        issue["changed"] = json!(["Priority: Low -> High"]);
        issue["responses"] = json!([null]);
        issue
    });
    let expected = json!({"server": "lab", "issues": issues});
    assert_eq!(json_of(&both("both-json", &server, "write", "edit", &options)), expected);
}

#[test]
fn nothing_is_sent_if_one_of_several_issues_cannot_be_changed() {
    let write = |name: &str, args: &[&str], code: i32, words: &[&str]| {
        for grade in ["preview", "write"] {
            let server = server();
            failed(&run(name, &lab(&server), &[&[grade, "issue"], args].concat()), code, words);
            assert_eq!(changes_of(&server), []);
        }
    };
    let sprint = &["edit", "PROJ-1", "PROJ-7", "PROJ-5", "--set", "Sprint=7"];
    write("one-refused", sprint, 2, &["nothing was changed", "\nPROJ-7: PROJ-7 is a sub-task"]);
    let same = &["edit", "PROJ-1", "PROJ-7", "PROJ-5", "--set", "Priority=Urgent"];
    let reason = "\nPROJ-1, PROJ-7, PROJ-5: Priority has no value \"Urgent\"; it has: High, Low\n";
    write("all-refused", same, 2, &["nothing was changed", reason]);
    let missing = &["edit", "PROJ-1", "PROJ-404", "--set", "Priority=High"];
    write("one-missing", missing, 4, &["PROJ-404: ", "404", "Issue Does Not Exist", "nothing was changed"]);
    write("twice", &["edit", "PROJ-1", "PROJ-1", "--set", "Priority=High"], 2, &["PROJ-1", "twice"]);
    write("no-key", &["edit", "PROJ-1", "Priority=High", "--set", "Priority=High"], 2, &["\"Priority=High\""]);
}

#[test]
fn a_failure_in_the_middle_says_which_issues_were_changed() {
    let call = |name: &str, code: u16| {
        let server = Server::by_line(move |line, _| match line {
            "POST /rest/api/2/issue/PROJ-5/transitions" if code == 0 => Reply { status: 0, ..ok(json!(0)) },
            "POST /rest/api/2/issue/PROJ-5/transitions" => status(code, json!({"errorMessages": ["No"], "errors": {}})),
            line => answer(line),
        });
        both(name, &server, "write", "transition", &["--to", "Start"])
    };
    let of = |key: &str| format!("issue {key} Login fails (Status: Open -> In Progress)");
    let (first, second) = (of("PROJ-1"), of("PROJ-5"));
    failed(&call("middle-no", 403), 4, &[&format!("; changed: {first}; not changed: {second}\n")]);
    let unsure = format!("; this may have been changed all the same: {second}; changed: {first}\n");
    failed(&call("middle-lost", 0), 1, &[&unsure]);
}

#[test]
fn issues_are_ranked_in_the_order_given() {
    let line = "PUT /rest/agile/1.0/issue/rank".to_owned();
    let cases = [
        ("--before", "before", [("PROJ-1", "rankBeforeIssue", "PROJ-9"), ("PROJ-5", "rankBeforeIssue", "PROJ-9")]),
        ("--after", "after", [("PROJ-1", "rankAfterIssue", "PROJ-9"), ("PROJ-5", "rankAfterIssue", "PROJ-1")]),
    ];
    for (option, word, sent) in cases {
        // The API of the boards knows no key in small letters.
        for (grade, target) in [("preview", "PROJ-9"), ("write", "proj-9")] {
            let server = server();
            let out = both(&format!("rank-{word}"), &server, grade, "rank", &[option, target]);
            done(&out);
            for (_, _, other) in sent {
                let title = if other == "PROJ-9" { "Release" } else { "Login fails" };
                let shown = format!("\nRank: {word} {other} {title}\n");
                let expected = sent.iter().filter(|(_, _, one)| *one == other).count();
                assert_eq!(out.stdout.matches(&shown).count(), expected, "{}", out.stdout);
            }
            let sent = sent.map(|(issue, place, other)| (line.clone(), json!({"issues": [issue], place: other})));
            assert_eq!(changes_of(&server), if grade == "write" { sent.to_vec() } else { vec![] });
        }
    }
}

/// What was not changed can be sent again as the message says it, and then comes to the same place.
#[test]
fn a_rank_that_fails_names_the_place_that_was_sent() {
    let call = |name: &str, reply: fn() -> Reply| {
        let server = Server::by_line(move |line, _| match line {
            "PUT /rest/agile/1.0/issue/rank" => reply(),
            _ => answer(line),
        });
        run(name, &lab(&server), &["write", "issue", "rank", "PROJ-1", "PROJ-5", "--after", "PROJ-9"])
    };
    let of = |key: &str, other: &str| format!("issue {key} Login fails (Rank: after {other})");
    let (first, second) = (of("PROJ-1", "PROJ-9 Release"), of("PROJ-5", "PROJ-1 Login fails"));
    let left = format!("; not changed: {first}, {second}\n");
    failed(&call("rank-no", || status(400, json!({"errorMessages": ["no"]}))), 1, &["answered 400: no", &left]);
    // The documentation of the API has an example in this form.
    let entry = || {
        let entry = json!({"issueId": 1, "issueKey": "PROJ-1", "status": 403, "errors": ["You may not", "Ask"]});
        status(207, json!({"entries": [entry]}))
    };
    failed(&call("rank-entry", entry), 4, &["error: server lab answered 403: You may not: Ask", &left]);
    let later = || status(207, json!({"entries": [{"issueKey": "PROJ-1", "status": 503, "errors": ["Try later"]}]}));
    failed(&call("rank-later", later), 1, &["error: server lab answered 503: Try later", &left]);
    let lost = format!("; this may have been changed all the same: {first}; not changed: {second}\n");
    let open = || status(207, json!({"entries": [{"issueKey": "PROJ-1", "status": 200}]}));
    failed(&call("rank-open", open), 1, &["does not name what was changed", &lost]);
    failed(&call("rank-lost", || status(0, json!(null))), 1, &[&lost]);
}

#[test]
fn a_rank_that_is_open_or_wrong_is_refused() {
    for (at, (args, code, words)) in [
        (&["PROJ-1"][..], 2, &["--before", "--after"][..]),
        (&["PROJ-1", "--before", "PROJ-9", "--after", "PROJ-5"], 2, &["--before", "--after"]),
        (&["PROJ-1", "PROJ-9", "--before", "PROJ-9"], 2, &["issue PROJ-9 Release", "itself", "nothing was changed"]),
        (&["PROJ-1", "PROJ-1", "--after", "PROJ-9"], 2, &["PROJ-1", "twice"]),
        (&["PROJ-1", "--after", "PROJ-404"], 4, &["PROJ-404: ", "Issue Does Not Exist"]),
        (&["PROJ-1", "PROJ-404", "--after", "PROJ-9"], 4, &["PROJ-404: ", "nothing was changed"]),
    ]
    .into_iter()
    .enumerate()
    {
        let server = server();
        failed(
            &run(&format!("rank-wrong-{at}"), &lab(&server), &[&["write", "issue", "rank"], args].concat()),
            code,
            words,
        );
        assert_eq!(changes_of(&server), []);
    }
}

/// Each of them is a request of its own, and no part of the PUT.
#[test]
fn watchers_are_added_and_removed() {
    let of_server = server();
    let options = ["--add", "watchers=lee", "--remove", "Watchers=currentUser()", "--set", "Priority=High"];
    let out = edit("watchers", &of_server, "write", &options);
    done(&out);
    let changes = "Priority: Low -> High\nWatchers: Kim (kim) -> Kim (kim), Lee (lee)\n\
                   Watchers: Kim (kim), Lee (lee) -> Lee (lee)\n";
    assert!(out.stdout.ends_with(&format!("(server lab)\n{changes}")), "{}", out.stdout);
    let requests = of_server.requests.lock().expect("requests");
    let sent: Vec<_> = requests.iter().filter(|request| !request.line.starts_with("GET ")).collect();
    let lines: Vec<_> = sent.iter().map(|request| request.line.as_str()).collect();
    let watchers = "/rest/api/2/issue/PROJ-1/watchers";
    let expected =
        ["PUT /rest/api/2/issue/PROJ-1", &format!("POST {watchers}"), &format!("DELETE {watchers}?username=kim")];
    assert_eq!(lines, expected);
    assert_eq!(sent[1].body, br#""lee""#);

    let of_server = server();
    let out = edit("watches-already", &of_server, "write", &["--add", "Watchers=currentUser()"]);
    done(&out);
    assert!(out.stdout.starts_with("No change of issue PROJ-1 Login fails\n"), "{}", out.stdout);
    assert_eq!(changes_of(&of_server), []);

    refused("no-watcher", &["--remove", "Watchers=lee"], &["does not have \"Lee (lee)\"; it has: Kim (kim)"]);
    refused("set-watchers", &["--set", "Watchers=lee"], &["Watchers", "--add", "--remove"]);
    refused("unknown-watcher", &["--add", "Watchers=Lee Min"], &["there is no user \"Lee Min\"", "Lee Min (lee)"]);
}
