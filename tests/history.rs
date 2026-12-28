//! Runs `read issue history` against servers of the test's own. The answers have the shape that Jira 9.12 gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Server, done, failed, json_of, lab, ok, run, status};

fn item(field: &str, old: Value, new: Value) -> Value {
    json!({"field": field, "fieldtype": "jira", "from": null, "fromString": old, "to": null, "toString": new})
}

/// An issue with these changes, each with its time and its fields, as Jira has them: the oldest first.
fn issue(changes: &[(&str, Vec<Value>)]) -> Value {
    let kim = json!({"name": "kim", "displayName": "Kim"});
    let histories: Vec<_> = changes
        .iter()
        .enumerate()
        .map(|(id, (at, items))| json!({"id": id.to_string(), "author": kim, "created": at, "items": items}))
        .collect();
    json!({
        "key": "PROJ-1",
        "fields": {"summary": "Login fails", "created": "2026-12-01T10:00:00.000+0900",
                   "creator": {"name": "lee", "displayName": "Lee"}},
        "changelog": {"startAt": 0, "maxResults": histories.len(), "total": histories.len(), "histories": histories}
    })
}

fn history(name: &str, issue: Value, options: &[&str]) -> (Out, Server) {
    let server = Server::start(move |_, _| ok(issue.clone()));
    let out = run(name, &lab(&server), &[&["read", "issue", "history", "PROJ-1"], options].concat());
    (out, server)
}

/// What is printed for one change, without the time and the user.
#[track_caller]
fn line(name: &str, change: Value) -> String {
    let (out, _) = history(name, issue(&[("2026-12-02T10:00:00.000+0900", vec![change])]), &[]);
    done(&out);
    let start = "2026-12-02T10:00:00.000+0900 | Kim (kim) | ";
    let lines: Vec<_> = out.stdout.lines().filter_map(|line| line.strip_prefix(start)).collect();
    assert_eq!(lines.len(), 1, "{}", out.stdout);
    lines[0].to_owned()
}

#[test]
fn each_changed_field_has_a_line_and_the_newest_is_the_first() {
    let changes = [
        ("2026-12-02T10:00:00.000+0900", vec![item("assignee", Value::Null, json!("Kim"))]),
        (
            "2026-12-03T10:00:00.000+0900",
            vec![item("status", json!("Open"), json!("Done")), item("resolution", Value::Null, json!("Fixed"))],
        ),
    ];
    let (out, server) = history("history", issue(&changes), &[]);
    done(&out);
    assert_eq!(server.lines(), ["GET /rest/api/2/issue/PROJ-1?expand=changelog&fields=summary%2Ccreated%2Ccreator"]);
    let expected = format!(
        "PROJ-1 Login fails
{}/browse/PROJ-1 (server lab)

Changes, the newest first. Texts are in Jira wiki markup, and long ones are cut; --json has all
WHEN | WHO | CHANGE
2026-12-03T10:00:00.000+0900 | Kim (kim) | status: Open -> Done
2026-12-03T10:00:00.000+0900 | Kim (kim) | resolution: - -> Fixed
2026-12-02T10:00:00.000+0900 | Kim (kim) | assignee: - -> Kim
2026-12-01T10:00:00.000+0900 | Lee (lee) | created
",
        server.url
    );
    assert_eq!(out.stdout, expected);
}

#[test]
fn json_has_the_changes_as_the_server_gives_them() {
    let issue = issue(&[("2026-12-02T10:00:00.000+0900", vec![item("labels", json!("a"), json!("a b"))])]);
    let (out, _) = history("json", issue.clone(), &["--json"]);
    assert_eq!(json_of(&out), json!({"server": "lab", "response": issue}));
}

/// Jira gives the text of a deleted comment in the place of its id.
#[test]
fn a_change_without_a_text_shows_the_id() {
    let mut change = item("Comment", Value::Null, Value::Null);
    change["from"] = json!("Seen *twice*\r\nFORGED");
    assert_eq!(line("deleted-comment", change), "Comment: Seen *twice*  FORGED -> -");
}

#[test]
fn a_time_is_shown_in_hours_and_minutes() {
    assert_eq!(line("time", item("timespent", Value::Null, json!("5400"))), "timespent: - -> 1h 30m");
}

/// Jira writes one for a new work log too, with the id as the old value, as if it were gone.
#[test]
fn the_id_of_a_work_log_is_not_shown() {
    let changes = vec![item("timespent", Value::Null, json!("60")), item("WorklogId", json!("10100"), Value::Null)];
    let (out, _) = history("worklog-id", issue(&[("2026-12-02T10:00:00.000+0900", changes)]), &[]);
    done(&out);
    assert!(out.stdout.contains(" | timespent: - -> 1m\n") && !out.stdout.contains("WorklogId"), "{}", out.stdout);
}

#[test]
fn a_long_text_is_cut_around_the_first_difference() {
    let same = "가".repeat(300);
    let (short, end) = ("x".repeat(200), "z".repeat(250));
    let before = "가".repeat(20);
    for (name, old, new, expected) in [
        ("fits", short.clone(), "y".to_owned(), format!("{short} -> y")),
        ("starts", format!("{short}x"), String::new(), format!("{short}[characters cut: 1] -> -")),
        (
            "differs",
            format!("{same}old"),
            format!("{same}new{end}"),
            format!(
                "[characters cut: 280]{before}old -> [characters cut: 280]{before}new{}[characters cut: 73]",
                &end[..177]
            ),
        ),
    ] {
        assert_eq!(line(name, item("description", json!(old), json!(new))), format!("description: {expected}"));
    }
}

#[test]
fn a_long_history_comes_in_parts() {
    let change = |n: usize| vec![item("summary", json!(format!("title {n}")), json!(format!("title {}", n + 1)))];
    let changes: Vec<_> = (0..500).map(|n| ("2026-12-02T10:00:00.000+0900", change(n))).collect();
    let (out, _) = history("parts", issue(&changes), &[]);
    assert_eq!(out.code, Some(0));
    assert!(out.stderr.contains("part 1 of 2 of the history"), "{}", out.stderr);
    assert!(out.stdout.contains("title 499 -> title 500") && !out.stdout.contains("created"), "{}", out.stdout);
    let (out, _) = history("parts", issue(&changes), &["--part", "all"]);
    done(&out);
    assert_eq!(out.stdout.lines().filter(|line| line.contains(" | Kim (kim) | ")).count(), 500);
}

#[test]
fn a_history_that_is_not_whole_says_so() {
    let mut issue = issue(&[("2026-12-02T10:00:00.000+0900", vec![item("status", json!("Open"), json!("Done"))])]);
    issue["changelog"]["total"] = json!(9);
    let (out, _) = history("not-whole", issue, &[]);
    done(&out);
    assert!(out.stdout.contains("\nThe server gave only 1 of 9 entries\n"), "{}", out.stdout);
}

#[test]
fn an_issue_that_is_not_there_is_not_found() {
    let server = Server::start(|_, _| status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})));
    let out = run("no-issue", &lab(&server), &["read", "issue", "history", "PROJ-9"]);
    failed(&out, 4, &["Issue Does Not Exist"]);
}
