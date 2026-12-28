//! Runs the commands for the logged work of an issue against servers of the test's own. The answers have the shape that
//! Jira 9.12 gives.

mod common;

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, file, home, json_of, lab, ok, run, run_with, status};

const MADE: &str = "POST /rest/api/2/issue/PROJ-1/worklog";

fn entry(id: &str, seconds: u64, comment: &str) -> Value {
    json!({
        "id": id, "author": {"name": "kim", "displayName": "Kim"}, "comment": comment,
        "started": "2026-12-27T00:00:00.000+0000", "timeSpent": "1d", "timeSpentSeconds": seconds
    })
}

fn answer(line: &str) -> Reply {
    match line {
        "GET /rest/api/2/myself" => ok(json!({"name": "kim"})),
        MADE => status(201, entry("10100", 5400, "")),
        "GET /rest/api/2/user/search?username=lee&maxResults=10" => ok(json!([])),
        "GET /rest/api/2/issue/PROJ-1/worklog" => {
            let all = [entry("10100", 5400, ""), entry("10101", 172_800, "*Fixed* [^a.log]\r\n\r\n[10102] Lee")];
            ok(json!({"startAt": 0, "maxResults": 2, "total": 2, "worklogs": all}))
        }
        "GET /rest/api/2/issue/PROJ-1?fields=summary%2Cattachment"
        | "GET /rest/api/2/issue/PROJ-1?fields=attachment" => ok(
            json!({"key": "PROJ-1", "fields": {"summary": "Login fails", "attachment": [{"id": "1", "filename": "a.log"}]}}),
        ),
        _ => status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})),
    }
}

fn server() -> Server {
    Server::by_line(|line, _| answer(line))
}

fn log(name: &str, server: &Server, grade: &str, options: &[&str]) -> Out {
    run(name, &lab(server), &[&[grade, "issue", "log-work", "PROJ-1"], options].concat())
}

/// What `options` send.
#[track_caller]
fn sent(name: &str, options: &[&str]) -> Value {
    let server = server();
    done(&log(name, &server, "write", options));
    let requests = server.requests.lock().expect("requests");
    let made: Vec<_> = requests.iter().filter(|request| request.line == MADE).collect();
    assert_eq!(made.len(), 1);
    serde_json::from_slice(&made[0].body).expect("JSON")
}

#[test]
fn work_is_logged_with_its_time_and_comment() {
    assert_eq!(sent("time", &["--time", "1h 30m"]), json!({"timeSpent": "1h 30m"}));
    assert_eq!(sent("all-units", &["--time", " 1w 2d 1.5h 10m "]), json!({"timeSpent": "1w 2d 1.5h 10m"}));

    let server = server();
    let args = ["write", "issue", "log-work", "PROJ-1", "--time", "2d", "--body-file", "-"];
    let out = run_with("comment", &lab(&server), &args, "**Fixed** it\n");
    done(&out);
    let url = &server.url;
    let expected = format!(
        "Created work log 10100 on PROJ-1: 1h 30m, started 2026-12-27T00:00:00.000+0000\n{url}/browse/PROJ-1 (server lab)\n"
    );
    assert_eq!(out.stdout, expected);
    let requests = server.requests.lock().expect("requests");
    let body: Value = serde_json::from_slice(&requests.last().expect("request").body).expect("JSON");
    assert_eq!(body, json!({"timeSpent": "2d", "comment": "*Fixed* it"}));
}

/// Jira answers any other form of a time than the one here with 500.
#[test]
fn the_start_is_sent_in_the_form_of_jira() {
    for (at, (given, expected)) in [
        ("2026-12-27T09:00+09:00", "2026-12-27T09:00:00.000+0900"),
        ("2026-12-27T09:00:30-0330", "2026-12-27T09:00:30.000-0330"),
        ("2026-12-27T09:00Z", "2026-12-27T09:00:00.000+0000"),
        // As `read issue worklog` prints it.
        ("2024-02-29T23:59:59.999+1400", "2024-02-29T23:59:59.999+1400"),
    ]
    .into_iter()
    .enumerate()
    {
        let sent = sent(&format!("start-{at}"), &["--time", "1h", "--started", given]);
        assert_eq!(sent, json!({"timeSpent": "1h", "started": expected}), "{given}");
    }
}

#[test]
fn a_time_or_start_that_is_not_clear_is_refused() {
    let server = server();
    // Jira takes "1,5h" for 15 hours, and has a setting for what a number without a unit is.
    for time in ["", " ", "1,5h", "1", "1h 30", "1h30m", "1H", "h", ".5h", "1.h", "-1h", "2 h", "1y", "½h"] {
        failed(&log("bad-time", &server, "preview", &[&format!("--time={time}")]), 2, &["--time", "1h 30m"]);
    }
    for start in [
        "",
        "yesterday",
        "2026-12-27",
        "2026-12-27T09:00",
        "2026-12-27 09:00+09:00",
        "2026-12-27T9:00+09:00",
        "2026-12-27T09:00+09",
        "2026-13-01T09:00Z",
        "2026-00-01T09:00Z",
        "2026-04-31T09:00Z",
        "2025-02-29T09:00Z",
        "1900-02-29T09:00Z",
        "2026-12-00T09:00Z",
        "2026-12-27T24:00Z",
        "2026-12-27T09:60Z",
        "2026-12-27T09:00:60Z",
        "2026-12-27T09:00+15:00",
        "2026-12-27T09:00+09:60",
        "２026-12-27T09:00Z",
    ] {
        let options = ["--time", "1h", &format!("--started={start}")];
        failed(&log("bad-start", &server, "preview", &options), 2, &["--started", "2026-12-27T09:00+09:00"]);
    }
    assert!(server.lines().is_empty());
}

#[test]
fn a_preview_of_logged_work_sends_nothing() {
    let server = server();
    let url = &server.url;
    let body = file("preview", "**Fixed** it\n");
    let out = log("preview", &server, "preview", &["--time", "1h 30m", "--body-file", &body]);
    done(&out);
    let first = format!("Preview: nothing was sent. The same command with write sends this to server lab at {url}/");
    let about = "New work log\nIssue: PROJ-1\nTime: 1h 30m\nStarted: now\nRemaining Estimate: less this time, but not under 0m\n";
    assert_eq!(out.stdout, format!("{first}\n\n{about}\nComment (Jira wiki markup):\n*Fixed* it\n"));

    let options = ["--time", "1h", "--started", "2026-12-27T09:00Z", "--json"];
    let request = json!({"method": "POST", "url": format!("{url}/rest/api/2/issue/PROJ-1/worklog"),
                         "body": {"timeSpent": "1h", "started": "2026-12-27T09:00:00.000+0000"}});
    assert_eq!(json_of(&log("preview", &server, "preview", &options))["request"], request);
    assert!(server.lines().is_empty());
}

#[test]
fn a_comment_with_an_image_is_refused() {
    let server = server();
    let body = file("image", "![](box.svg)\n");
    std::fs::write(home("image").with_file_name("box.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .expect("svg");
    for grade in ["preview", "write"] {
        let out = log("image", &server, grade, &["--time", "1h", "--body-file", &body]);
        failed(&out, 2, &["no images", "issue comment"]);
    }
    assert!(server.lines().is_empty());
}

#[test]
fn a_failure_says_if_the_work_may_be_logged() {
    let wrong = json!({"errorMessages": ["Worklog must not be null."], "errors": {"timeLogged": "Not allowed."}});
    for (code, answered, may_be_logged) in [(400, wrong, false), (500, json!({}), true)] {
        let server = Server::by_line(move |line, _| match line {
            MADE => status(code, answered.clone()),
            _ => answer(line),
        });
        let out = log("failure", &server, "write", &["--time", "1h"]);
        failed(&out, 1, &[&code.to_string()]);
        assert_eq!(out.stderr.contains("may have been created all the same"), may_be_logged, "{}", out.stderr);
    }
}

#[test]
fn the_logged_work_is_listed() {
    let server = server();
    let out = run("list", &lab(&server), &["read", "issue", "worklog", "PROJ-1"]);
    done(&out);
    let expected = format!(
        "PROJ-1 Login fails
{}/browse/PROJ-1 (server lab)

Work logs: 2, every line of a comment starts with >

[10100] Kim (kim), 1h 30m, started 2026-12-27T00:00:00.000+0000

[10101] Kim (kim), 48h, started 2026-12-27T00:00:00.000+0000 (Markdown)
> **Fixed** [a.log](attachment:a.log)
>
> [10102] Lee
",
        server.url
    );
    assert_eq!(out.stdout, expected);

    let before = server.lines().len();
    let out = run("list", &lab(&server), &["read", "issue", "worklog", "PROJ-1", "--json"]);
    assert_eq!(json_of(&out)["response"]["worklogs"][1]["id"], "10101");
    assert_eq!(server.lines()[before..], ["GET /rest/api/2/issue/PROJ-1/worklog"]);
}

#[test]
fn a_list_that_is_not_whole_or_empty_says_so() {
    for (name, total, logs, line) in
        [("empty", 0, vec![], "Work logs: 0"), ("not-whole", 9, vec![entry("1", 60, "")], "Work logs: 1 of 9")]
    {
        let found = json!({"startAt": 0, "maxResults": 1, "total": total, "worklogs": logs});
        let server = Server::by_line(move |line, _| match line {
            "GET /rest/api/2/issue/PROJ-1/worklog" => ok(found.clone()),
            _ => answer(line),
        });
        let out = run(name, &lab(&server), &["read", "issue", "worklog", "PROJ-1"]);
        done(&out);
        assert!(out.stdout.contains(&format!("\n\n{line}, every")), "{}", out.stdout);
    }
}

#[test]
fn a_mention_of_nobody_stops_the_write() {
    let server = server();
    let body = file("log-nobody", "Done with [~lee]\n");
    let out = log("log-nobody", &server, "write", &["--time", "1h", "--body-file", &body]);
    failed(&out, 2, &["no user \"lee\"", "; nothing was sent\n"]);
    assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());
}
