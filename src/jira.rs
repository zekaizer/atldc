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

pub fn show_text(client: &Client<'_>, issue: &Value) -> Long {
    let fields = &issue["fields"];
    let text = |value: &Value| value.as_str().unwrap_or_default().replace("\r\n", "\n");
    let key = text(&issue["key"]);
    let head =
        format!("{key} {}\n{} (server {})\n\n", text(&fields["summary"]), client.url(&["browse", &key]), client.server);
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
    let mut bodies = vec![("Description", "description")];
    for (_, name, id) in names {
        if id == "environment" || issue["schema"][id]["custom"] == TEXT {
            bodies.push((name, id));
        } else if let Some(value) = plain(&fields[id]) {
            out += &format!("{name}: {value}\n");
        }
    }

    let markdown = |wiki: &str| {
        let markdown = wiki_to_markdown(wiki);
        (save::format(&markdown.lost), markdown.text)
    };
    for (name, id) in bodies {
        if let Some(wiki) = plain(&fields[id]) {
            let (format, body) = markdown(&wiki);
            out += &format!("\n{name} ({format}):\n{body}\n");
        }
    }
    let comments = fields["comment"]["comments"].as_array().map_or(&[][..], Vec::as_slice);
    out += &format!("\nComments: {}\n", fields["comment"]["total"].as_u64().unwrap_or(comments.len() as u64));
    for comment in comments {
        let author = plain(&comment["author"]).unwrap_or_else(|| "-".to_owned());
        let [id, created] = [&comment["id"], &comment["created"]].map(text);
        let (format, body) = markdown(comment["body"].as_str().unwrap_or_default());
        out += &format!("\n[{id}] {author}, {created} ({format})\n{body}\n");
    }
    Long { what: "issue", head, body: out, markdown: true }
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
    let attachments = issue["fields"]["attachment"].as_array().map_or(&[][..], Vec::as_slice);
    let has = |image: &Svg| attachments.iter().any(|known| known["filename"] == image.name.as_str());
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

/// A field value as one would read it. `None` if the field is empty.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) if text.starts_with(SPRINT) => Some(sprint(text).unwrap_or_else(|| text.clone())),
        Value::String(text) => Some(text.trim_end().replace("\r\n", "\n")).filter(|text| !text.is_empty()),
        Value::Array(items) => {
            Some(items.iter().filter_map(plain).collect::<Vec<_>>().join(", ")).filter(|text| !text.is_empty())
        }
        Value::Object(_) => Some(object(value).unwrap_or_else(|| "(only in --json)".to_owned())),
        other => Some(other.to_string()),
    }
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
