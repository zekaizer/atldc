//! The work that is logged on an issue.

use serde_json::{Value, json};
use url::Url;

use crate::http::{Client, Failure, Request, below};
use crate::jira::{self, Listed, hours, or_dash, text};
use crate::parts::Long;

/// A time to log. Jira takes `1,5h` for 15 hours, and has a setting for what a number without a unit is.
pub fn time(text: &str) -> Result<String, &'static str> {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let is_part = |part: &&str| {
        let number = part.strip_suffix(['w', 'd', 'h', 'm']).unwrap_or_default();
        number.split('.').count() <= 2 && number.split('.').all(is_number)
    };
    let parts: Vec<_> = text.split_whitespace().collect();
    if parts.is_empty() || !parts.iter().all(is_part) {
        return Err("give each number with its unit, which is w, d, h or m, as in \"1h 30m\" or \"1.5h\"");
    }
    Ok(parts.join(" "))
}

/// A date and time with its zone, in the one form that Jira takes. It answers any other with 500, as if it had failed.
pub fn moment(text: &str) -> Result<String, &'static str> {
    const WRONG: &str = "give the date, the time and the time zone, as in 2026-12-27T09:00+09:00";
    let (when, zone) = match text.strip_suffix('Z') {
        Some(when) => (when, "+0000".to_owned()),
        None => {
            let (when, zone) = text.split_at(text.rfind(['+', '-']).ok_or(WRONG)?);
            (when, zone.replace(':', ""))
        }
    };
    let rest = match when.len() {
        16 => ":00.000",
        19 => ".000",
        _ => "",
    };
    let whole = format!("{when}{rest}{zone}");
    let form = whole.replace(|c: char| c.is_ascii_digit(), "0");
    if !["0000-00-00T00:00:00.000+0000", "0000-00-00T00:00:00.000-0000"].contains(&form.as_str()) {
        return Err(WRONG);
    }
    let number = |from: usize, to: usize| whole[from..to].bytes().fold(0, |n, b| n * 10 + u32::from(b - b'0'));
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let days = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let is_date = (1..=12).contains(&month) && (1..=days).contains(&day);
    let is_time = number(11, 13) < 24 && number(14, 16) < 60 && number(17, 19) < 60;
    let is_zone = number(24, 28) <= 1400 && number(26, 28) < 60;
    if is_date && is_time && is_zone { Ok(whole) } else { Err(WRONG) }
}

/// Without a start, Jira takes the present time. `comment` can be empty.
pub fn log(base: &Url, key: &str, time: &str, started: Option<&str>, comment: &str) -> Request {
    let mut body = json!({"timeSpent": time});
    if let Some(started) = started {
        body["started"] = json!(started);
    }
    if !comment.is_empty() {
        body["comment"] = json!(comment);
    }
    Request::post(below(&jira::issue_url(base, key), &["worklog"]), body)
}

/// The new work log as the server has taken it, and the URL of the issue.
pub fn made_text(base: &Url, key: &str, made: &Value) -> String {
    format!("work log {} on {key}: {}\n{}", text(&made["id"]), about(made), below(base, &["browse", key]))
}

/// How long the work took and when it began.
fn about(log: &Value) -> String {
    let time = hours(&log["timeSpentSeconds"]).unwrap_or_else(|| "-".to_owned());
    format!("{time}, started {}", text(&log["started"]))
}

/// All work that is logged on the issue `key`. The issue itself has 20 entries at most.
pub fn get(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key, "worklog"], &[], "worklogs")
}

/// The entries in `found`, which is an answer of `get` or the field of an issue.
pub fn entries(found: &Value) -> Listed<'_> {
    Listed::of(found, "worklogs")
}

pub fn show(client: &Client<'_>, key: &str, found: &Value) -> Result<Long, Failure> {
    let issue = client.get(&["rest", "api", "2", "issue", key], &[("fields", "summary,attachment")], "key")?;
    let names = jira::attachment_names(&issue);
    let logs = entries(found);
    let of_total = if logs.missing() > 0 { format!(" of {}", logs.total) } else { String::new() };
    let mut body = format!("Work logs: {}{of_total}, every line of a comment starts with >\n", logs.given.len());
    for log in logs.given {
        body += &format!("\n[{}] {}, {}", text(&log["id"]), or_dash(&log["author"]), about(log));
        body += &match log["comment"].as_str().filter(|comment| !comment.trim().is_empty()) {
            Some(comment) => {
                let (format, comment) = jira::quoted(comment, &names);
                format!(" ({format})\n{comment}\n")
            }
            None => "\n".to_owned(),
        };
    }
    Ok(Long { what: "work log", head: jira::head(client, &issue), body, markdown: true })
}
