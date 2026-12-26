use std::path::Path;

use dc_markup::{Svg, wiki_to_markdown};
use serde_json::{Value, json};
use url::Url;

use crate::http::{Client, Failure, Post, below};
use crate::parts::Long;
use crate::save;

/// The key in `target`, which is a key or the URL of an issue.
pub fn key(target: &str) -> Result<String, String> {
    let found = match Url::parse(target) {
        Ok(url) => {
            let selected = url.query_pairs().find(|(name, _)| name == "selectedIssue").map(|(_, key)| key.into_owned());
            let segments: Vec<&str> = url.path_segments().into_iter().flatten().collect();
            let last = match segments[..] {
                [.., "browse" | "issues", key] => Some(key.to_owned()),
                _ => None,
            };
            last.or(selected)
        }
        Err(_) => Some(target.to_owned()),
    };
    found
        .filter(|key| is_key(key))
        .ok_or_else(|| format!("{target:?} is not an issue key such as PROJ-123, or its URL"))
}

fn is_key(text: &str) -> bool {
    text.split_once('-').is_some_and(|(project, number)| {
        !project.is_empty()
            && project.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
    })
}

pub fn search(client: &Client<'_>, jql: &str, limit: u32) -> Result<Value, Failure> {
    let query = [("jql", jql), ("maxResults", &limit.to_string()), ("fields", "summary,status,assignee")];
    client.get(&["rest", "api", "2", "search"], &query)
}

pub fn search_text(client: &Client<'_>, found: &Value) -> String {
    let issues = found["issues"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = crate::count(issues.len(), &found["total"], "issue", client.server);
    if !issues.is_empty() {
        out += "KEY | STATUS | ASSIGNEE | SUMMARY\n";
    }
    for issue in issues {
        let fields = &issue["fields"];
        let cell = |value| plain(value).unwrap_or_else(|| "-".to_owned());
        let [key, status, assignee, summary] =
            [&issue["key"], &fields["status"], &fields["assignee"], &fields["summary"]].map(cell);
        out += &format!("{key} | {status} | {assignee} | {summary}\n");
    }
    out
}

pub fn show(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key], &[("expand", "names,schema")])
}

/// Shown elsewhere in the text, or of no use in it.
const APART: [&str; 13] = [
    "summary",
    "description",
    "comment",
    "project",
    "votes",
    "watches",
    "worklog",
    "workratio",
    "progress",
    "aggregateprogress",
    "timetracking",
    "thumbnail",
    "lastViewed",
];
/// Kinds of custom field that hold values for Jira itself. Their names depend on the language of the user.
const INTERNAL: [&str; 2] = [
    "com.atlassian.jira.plugins.jira-development-integration-plugin:devsummary",
    "com.pyxis.greenhopper.jira:gh-lexo-rank",
];
/// The kind of a custom field with several lines of text.
const TEXT: &str = "com.atlassian.jira.plugin.system.customfieldtypes:textarea";
const FIRST: [&str; 11] = [
    "issuetype",
    "status",
    "resolution",
    "priority",
    "assignee",
    "reporter",
    "created",
    "updated",
    "duedate",
    "parent",
    "labels",
];

fn text(value: &Value) -> String {
    one_line(value.as_str().unwrap_or_default())
}

/// `text` without what would start a line, or command a terminal.
fn one_line(text: &str) -> String {
    text.replace(|c: char| c.is_control() || LINE_ENDS.contains(&c), " ")
}

/// The ends of a line and of a paragraph in Unicode. Markdown has them as text, but a reader can take them for a line break.
const LINE_ENDS: [char; 2] = ['\u{2028}', '\u{2029}'];

fn head(client: &Client<'_>, issue: &Value) -> String {
    let (key, summary) = (text(&issue["key"]), text(&issue["fields"]["summary"]));
    format!("{key} {summary}\n{} (server {})\n\n", client.url(&["browse", &key]), client.server)
}

/// The fields with a short value, a line each, and the names and values of those that hold wiki markup.
fn fields_text(issue: &Value) -> (String, Vec<(&str, &str)>) {
    let fields = &issue["fields"];
    let mut out = String::new();
    let mut names: Vec<(usize, &str, &str)> = issue["names"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, _)| !APART.contains(&id.as_str()))
        .filter(|(id, _)| !issue["schema"][id]["custom"].as_str().is_some_and(|kind| INTERNAL.contains(&kind)))
        .map(|(id, name)| {
            let place = FIRST.iter().position(|first| first == id).unwrap_or(FIRST.len());
            (place, name.as_str().unwrap_or(id), id.as_str())
        })
        .collect();
    names.sort_unstable();
    let mut bodies: Vec<_> = wiki(&fields["description"]).map(|wiki| ("Description", wiki)).into_iter().collect();
    for (_, name, id) in names {
        if id == "environment" || issue["schema"][id]["custom"] == TEXT {
            bodies.extend(wiki(&fields[id]).map(|wiki| (name, wiki)));
        } else if let Some(value) = plain(&fields[id]) {
            out += &format!("{name}: {value}\n");
        }
    }
    (out, bodies)
}

fn comments(issue: &Value) -> (&[Value], u64) {
    let comments = &issue["fields"]["comment"];
    let shown = comments["comments"].as_array().map_or(&[][..], Vec::as_slice);
    (shown, comments["total"].as_u64().unwrap_or(shown.len() as u64))
}

pub fn show_text(client: &Client<'_>, issue: &Value) -> Long {
    let (mut out, bodies) = fields_text(issue);
    let names = attachment_names(issue);
    let markdown = |wiki: &str| {
        let markdown = wiki_to_markdown(wiki, &names, &|_| None);
        let mut format = save::format(&markdown);
        let body = quote(&markdown.text);
        if body.lines().any(is_like_a_comment) {
            format += "; a line in this text looks like the heading of a comment, but is not one";
        }
        (format, body)
    };
    for (name, wiki) in bodies {
        let (format, body) = markdown(wiki);
        out += &format!("\n{name} ({format}):\n{body}\n");
    }
    let (comments, total) = comments(issue);
    out += &format!("\nComments: {total}, every line of a body starts with >\n");
    for comment in comments {
        let author = plain(&comment["author"]).unwrap_or_else(|| "-".to_owned());
        let [id, created] = [&comment["id"], &comment["created"]].map(text);
        let (format, body) = markdown(comment["body"].as_str().unwrap_or_default());
        out += &format!("\n[{id}] {author}, {created} ({format})\n{body}\n");
    }
    Long { what: "issue", head: head(client, issue), body: out, markdown: true }
}

/// Without a `>` before its lines, a text could go on with a comment of someone else.
fn quote(text: &str) -> String {
    let line = |line: &str| if line.is_empty() { ">".to_owned() } else { format!("> {line}") };
    text.replace(LINE_ENDS, " ").split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// Whether `line` has a number, then the end of parentheses, and then a year, as the heading of a comment does.
/// Broad, as few readers doubt a forged heading that has no warning.
fn is_like_a_comment(line: &str) -> bool {
    let is_year = |number: &str| number.len() == 4 && number.starts_with("20");
    let after_name = line.find(char::is_numeric).and_then(|at| line[at..].split_once([')', '）']));
    after_name.is_some_and(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).any(is_year))
}

/// Writes the description to `file` and says what the other fields are.
pub fn save(client: &Client<'_>, issue: &Value, file: &Path) -> Result<String, Failure> {
    let key = text(&issue["key"]);
    let Some(wiki) = wiki(&issue["fields"]["description"]) else {
        return Err(Failure::new(Failure::OTHER, format!("issue {key} has no description, so nothing was saved")));
    };
    let download = |name: &str| {
        // Jira shows the last of the attachments with one name.
        let named = attachments(issue).iter().filter(|attachment| attachment["filename"] == name);
        let id = named.filter_map(|attachment| attachment["id"].as_str()?.parse::<u64>().ok()).max();
        let none = || Failure::new(Failure::NOT_FOUND, format!("issue {key} has no attachment {name}"));
        client.download(&client.url(&["secure", "attachment", &id.ok_or_else(none)?.to_string(), name]))
    };
    let names = attachment_names(issue);
    let saved = save::save("Description", file, download, |image| Ok(wiki_to_markdown(wiki, &names, image)))?;

    let (mut out, bodies) = fields_text(issue);
    for (name, _) in &bodies[1..] {
        out += &format!("{name}: not shown with --save\n");
    }
    out += &format!("Comments: {}, not shown with --save\n", comments(issue).1);
    Ok(head(client, issue) + &out + &saved)
}

fn attachments(issue: &Value) -> &[Value] {
    issue["fields"]["attachment"].as_array().map_or(&[], Vec::as_slice)
}

fn attachment_names(issue: &Value) -> Vec<&str> {
    attachments(issue).iter().filter_map(|attachment| attachment["filename"].as_str()).collect()
}

pub fn create(base: &Url, project: &str, kind: &str, title: &str, description: Option<&str>) -> Post {
    let mut fields = json!({"project": {"key": project}, "issuetype": {"name": kind}, "summary": title});
    if let Some(description) = description {
        fields["description"] = json!(description);
    }
    Post { url: below(base, &["rest", "api", "2", "issue"]), body: json!({"fields": fields}) }
}

pub fn comment(base: &Url, key: &str, body: &str) -> Post {
    Post { url: below(base, &["rest", "api", "2", "issue", key, "comment"]), body: json!({"body": body}) }
}

pub fn attachments_url(base: &Url, key: &str) -> Url {
    below(base, &["rest", "api", "2", "issue", key, "attachments"])
}

/// The images that the issue does not have. What has the same name has the same content.
pub fn missing<'a>(client: &Client<'_>, key: &str, images: &'a [Svg]) -> Result<Vec<&'a Svg>, Failure> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    let issue = client.get(&["rest", "api", "2", "issue", key], &[("fields", "attachment")])?;
    let has = |image: &Svg| attachments(&issue).iter().any(|known| known["filename"] == image.name.as_str());
    Ok(images.iter().filter(|image| !has(image)).collect())
}

/// The new issue and its URL. The answer does not have the title.
pub fn made_issue_text(base: &Url, title: &str, made: &Value) -> String {
    let key = made["key"].as_str().unwrap_or("-");
    format!("issue {key} {title}\n{}", below(base, &["browse", key]))
}

/// The new comment on the issue `key` and its URL.
pub fn made_comment_text(base: &Url, key: &str, made: &Value) -> String {
    let id = made["id"].as_str().unwrap_or("-");
    let mut url = below(base, &["browse", key]);
    url.query_pairs_mut().append_pair("focusedCommentId", id);
    format!("comment {id} on {key}\n{url}")
}

/// A text in wiki markup. `None` if the field is empty.
fn wiki(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

/// A field value as one would read it, in one line. `None` if the field is empty.
fn plain(value: &Value) -> Option<String> {
    let shown = match value {
        Value::Null => None,
        Value::String(text) if text.starts_with(SPRINT) => Some(sprint(text).unwrap_or_else(|| text.clone())),
        Value::String(text) => Some(text.trim_end().to_owned()).filter(|text| !text.is_empty()),
        Value::Array(items) => {
            Some(items.iter().filter_map(plain).collect::<Vec<_>>().join(", ")).filter(|text| !text.is_empty())
        }
        Value::Object(_) => Some(object(value).unwrap_or_else(|| "(only in --json)".to_owned())),
        other => Some(other.to_string()),
    };
    shown.map(|text| one_line(&text))
}

/// Jira 9.12 sends a sprint as the text that Java makes of the object.
const SPRINT: &str = "com.atlassian.greenhopper.service.sprint.Sprint@";

fn sprint(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("state=")?;
    let (state, rest) = rest.split_once(",name=")?;
    let (name, _) = rest.split_once(",startDate=")?;
    Some(format!("{name} ({state})"))
}

fn object(value: &Value) -> Option<String> {
    let text = |name: &str| value[name].as_str();
    for (direction, issue) in [("outward", "outwardIssue"), ("inward", "inwardIssue")] {
        if value[issue].is_object() {
            return Some(format!("{} {}", value["type"][direction].as_str()?, object(&value[issue])?));
        }
    }
    if let Some(shown) = text("displayName") {
        return Some(text("name").map_or(shown.to_owned(), |name| format!("{shown} ({name})")));
    }
    if let (Some(key), Some(summary)) = (text("key"), value["fields"]["summary"].as_str()) {
        return Some(format!("{key} {summary}"));
    }
    if let (Some(parent), Some(child)) = (text("value"), value["child"]["value"].as_str()) {
        return Some(format!("{parent} > {child}"));
    }
    ["name", "value", "filename"].iter().find_map(|name| text(name)).map(str::to_owned)
}
