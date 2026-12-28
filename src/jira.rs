use std::path::Path;

use dc_markup::{Image, wiki_to_markdown};
use serde_json::{Map, Value, json};
use url::Url;

use crate::change::{self, Attachment, Contents, Old};
use crate::http::{Client, Failure, Request, below};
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
    client.get(&["rest", "api", "2", "search"], &query, "issues")
}

pub fn search_text(client: &Client<'_>, found: &Value, limit: u32) -> String {
    let issues = found["issues"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = crate::count(issues.len(), &found["total"], limit, &found["maxResults"], "issue", client.server);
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
    client.get(&["rest", "api", "2", "issue", key], &[("expand", "names,schema")], "key")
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

/// The fields that a new issue of the type `kind` can have.
pub fn new_fields(client: &Client<'_>, project: &str, kind: &str) -> Result<Value, Failure> {
    let path = ["rest", "api", "2", "issue", "createmeta", project, "issuetypes"];
    let kinds = client.all(&path, &[], "values")?;
    let Some(found) = kinds.iter().find(|known| known["name"] == kind) else {
        let names: Vec<_> = kinds.iter().map(|known| text(&known["name"])).collect();
        let message = format!("project {project} has no issue type {kind:?} for you; it has: {}", names.join(", "));
        return Err(Failure::new(Failure::NOT_FOUND, message));
    };
    client.all(&[&path[..], &[&text(&found["id"])]].concat(), &[], "values").map(Value::Array)
}

/// Fields of a new issue that `issue create` has an option for.
pub const WITH_OPTION: [(&str, &str); 4] =
    [("project", "--project"), ("issuetype", "--type"), ("summary", "--title"), ("description", "--body-file")];
/// More values of a field than this are only counted.
const MOST_VALUES: usize = 20;

pub fn new_fields_text(client: &Client<'_>, project: &str, kind: &str, found: &Value) -> String {
    let fields = found.as_array().map_or(&[][..], Vec::as_slice);
    let mut rows: Vec<_> = fields
        .iter()
        .map(|field| {
            // Jira does not say that it takes the user for the reporter.
            let has_default = field["hasDefaultValue"] == true || field["fieldId"] == "reporter";
            let needed = match (field["required"] == true, has_default) {
                (true, false) => (0, "yes"),
                (true, true) => (1, "has default"),
                (false, _) => (2, "no"),
            };
            (needed, text(&field["fieldId"]), field)
        })
        .collect();
    rows.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut out = format!("{} fields of a new {kind} in project {project} on server {}\n", rows.len(), client.server);
    out += "NEEDED | ID | TYPE | NAME | VALUES\n";
    for ((_, needed), id, field) in rows {
        let schema = &field["schema"];
        let items = schema["items"].as_str().map_or(String::new(), |items| format!(" of {}", one_line(items)));
        let values = match WITH_OPTION.iter().find(|(known, _)| *known == id) {
            Some((_, option)) => format!("given with {option}"),
            None => values(&field["allowedValues"]).unwrap_or_else(|| "-".to_owned()),
        };
        out += &format!("{needed} | {id} | {}{items} | {} | {values}\n", text(&schema["type"]), text(&field["name"]));
    }
    out
}

/// The values that a field allows. `None` if it does not say.
fn values(allowed: &Value) -> Option<String> {
    let all = allowed.as_array().filter(|all| !all.is_empty())?;
    let shown = all.iter().take(MOST_VALUES).map(|value| {
        let shown = plain(value).unwrap_or_default();
        values(&value["children"]).map_or(shown.clone(), |children| format!("{shown} ({children})"))
    });
    let shown = shown.collect::<Vec<_>>().join(", ");
    let more = all.len().saturating_sub(MOST_VALUES);
    Some(if more == 0 { shown } else { format!("{shown}, and {more} more in --json") })
}

fn text(value: &Value) -> String {
    one_line(value.as_str().unwrap_or_default())
}

/// `text` without what would start a line, or command a terminal.
pub fn one_line(text: &str) -> String {
    text.replace(|c: char| c.is_control() || LINE_ENDS.contains(&c), " ")
}

/// The ends of a line and of a paragraph in Unicode. Markdown has them as text, but a reader can take them for a line break.
const LINE_ENDS: [char; 2] = ['\u{2028}', '\u{2029}'];

fn description(issue: &Value) -> &str {
    issue["fields"]["description"].as_str().unwrap_or_default()
}

fn head(client: &Client<'_>, issue: &Value) -> String {
    let (key, summary) = (text(&issue["key"]), text(&issue["fields"]["summary"]));
    format!("{key} {summary}\n{} (server {})\n\n", client.url(&["browse", &key]), client.server)
}

/// Fails if `issue` lacks one of the fields in `only`, which has names and ids.
pub fn refuse_unknown(issue: &Value, only: &[String]) -> Result<(), Failure> {
    let known = |wanted: &str| {
        issue["names"].as_object().into_iter().flatten().any(|(id, name)| id == wanted || name == wanted)
    };
    let unknown: Vec<_> = only.iter().map(|wanted| wanted.trim()).filter(|wanted| !known(wanted)).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let unknown = unknown.iter().map(|wanted| format!("{wanted:?}")).collect::<Vec<_>>().join(", ");
    Err(Failure::new(Failure::NOT_FOUND, format!("issue {} has no field {unknown}", text(&issue["key"]))))
}

/// The hash of the description and the fields with a short value, a line each, and the names and values of those that hold
/// wiki markup.
///
/// `only` has the names and ids of the fields to show, also if they are empty. Without any, all are shown that are not
/// empty.
fn fields_text<'a>(issue: &'a Value, only: &[String]) -> (String, Vec<(&'a str, &'a str)>) {
    let fields = &issue["fields"];
    let is_chosen = |id: &str, name: &Value| {
        if !only.is_empty() {
            let is_apart = ["description", "comment"].contains(&id);
            return !is_apart && only.iter().any(|wanted| wanted.trim() == id || name == wanted.trim());
        }
        let kind = issue["schema"][id]["custom"].as_str();
        !APART.contains(&id) && !kind.is_some_and(|kind| INTERNAL.contains(&kind))
    };
    let mut out = format!("Body hash: {}\n", crate::body_hash(description(issue)));
    let mut names: Vec<(usize, &str, &str)> = issue["names"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, name)| is_chosen(id, name))
        .map(|(id, name)| {
            let place = FIRST.iter().position(|first| first == id).unwrap_or(FIRST.len());
            (place, name.as_str().unwrap_or(id), id.as_str())
        })
        .collect();
    names.sort_unstable();
    let mut bodies: Vec<_> = wiki(&fields["description"]).map(|wiki| ("Description", wiki)).into_iter().collect();
    for (_, name, id) in names {
        let is_wiki = id == "environment" || issue["schema"][id]["custom"] == TEXT;
        if let Some(wiki) = wiki(&fields[id]).filter(|_| is_wiki) {
            bodies.push((name, wiki));
        } else if let Some(value) = plain(&fields[id]).filter(|_| !is_wiki) {
            out += &format!("{name}: {value}\n");
        } else if !only.is_empty() {
            out += &format!("{name}: -\n");
        }
    }
    (out, bodies)
}

fn comments(issue: &Value) -> (&[Value], u64) {
    let comments = &issue["fields"]["comment"];
    let shown = comments["comments"].as_array().map_or(&[][..], Vec::as_slice);
    (shown, comments["total"].as_u64().unwrap_or(shown.len() as u64))
}

pub fn show_text(client: &Client<'_>, issue: &Value, only: &[String]) -> Long {
    let (mut out, bodies) = fields_text(issue, only);
    let names = attachment_names(issue);
    let markdown = |wiki: &str| {
        let markdown = wiki_to_markdown(wiki, &names, &|_| None);
        (save::format(&markdown), quote(&markdown.text))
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
        let wiki = comment["body"].as_str().unwrap_or_default();
        let ((format, body), hash) = (markdown(wiki), crate::body_hash(wiki));
        out += &format!("\n[{id}] {author}, {created}, body hash {hash} ({format})\n{body}\n");
    }
    Long { what: "issue", head: head(client, issue), body: out, markdown: true }
}

/// Without a `>` before its lines, a text could go on with a comment of someone else.
pub fn quote(text: &str) -> String {
    let line = |line: &str| if line.is_empty() { ">".to_owned() } else { format!("> {line}") };
    text.replace(LINE_ENDS, " ").split('\n').map(line).collect::<Vec<_>>().join("\n")
}

pub fn show_comment(client: &Client<'_>, key: &str, id: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key, "comment", id], &[], "id")
}

/// The issue `key` with its attachments only.
fn with_attachments(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key], &[("fields", "attachment")], "key")
}

fn comment_head(client: &Client<'_>, key: &str, comment: &Value) -> String {
    let [id, created, updated] = [&comment["id"], &comment["created"], &comment["updated"]].map(text);
    let user = |user: &Value| plain(user).unwrap_or_else(|| "-".to_owned());
    let mut out =
        format!("Comment {id} on {key}\n{} (server {})\n\n", comment_link(client.base, key, &id), client.server);
    out += &format!("Author: {}, {created}\n", user(&comment["author"]));
    if updated != created {
        out += &format!("Updated: {updated}, {}\n", user(&comment["updateAuthor"]));
    }
    let visibility = &comment["visibility"];
    if visibility.is_object() {
        out += &format!("Visible to: {} {}\n", text(&visibility["type"]), text(&visibility["value"]));
    }
    out + &format!("Body hash: {}\n", crate::body_hash(comment["body"].as_str().unwrap_or_default()))
}

pub fn comment_text(client: &Client<'_>, key: &str, comment: &Value) -> Result<Long, Failure> {
    let issue = with_attachments(client, key)?;
    let markdown = wiki_to_markdown(comment["body"].as_str().unwrap_or_default(), &attachment_names(&issue), &|_| None);
    let head = format!("{}\nBody ({}):\n", comment_head(client, key, comment), save::format(&markdown));
    Ok(Long { what: "comment", head, body: markdown.text + "\n", markdown: true })
}

pub fn save_comment(client: &Client<'_>, key: &str, comment: &Value, file: &Path) -> Result<String, Failure> {
    let issue = with_attachments(client, key)?;
    let saved = save_body(client, &issue, "Body", comment["body"].as_str().unwrap_or_default(), file)?;
    Ok(comment_head(client, key, comment) + &saved)
}

/// Writes `wiki`, which is a text of the issue, to `file`.
fn save_body(client: &Client<'_>, issue: &Value, what: &str, wiki: &str, file: &Path) -> Result<String, Failure> {
    let key = text(&issue["key"]);
    let download = |name: &str| {
        // Jira shows the last of the attachments with one name.
        let named = attachments(issue).iter().filter(|attachment| attachment["filename"] == name);
        let id = named.filter_map(|attachment| attachment["id"].as_str()?.parse::<u64>().ok()).max();
        let none = || Failure::new(Failure::NOT_FOUND, format!("issue {key} has no attachment {name}"));
        client.download(&client.url(&["secure", "attachment", &id.ok_or_else(none)?.to_string(), name]))
    };
    let names = attachment_names(issue);
    save::save(what, file, download, |image| Ok(wiki_to_markdown(wiki, &names, image)))
}

/// Writes the description to `file` and says what the other fields are.
pub fn save(client: &Client<'_>, issue: &Value, only: &[String], file: &Path) -> Result<String, Failure> {
    let key = text(&issue["key"]);
    let Some(wiki) = wiki(&issue["fields"]["description"]) else {
        return Err(Failure::new(Failure::OTHER, format!("issue {key} has no description, so nothing was saved")));
    };
    let saved = save_body(client, issue, "Description", wiki, file)?;

    let (mut out, bodies) = fields_text(issue, only);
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

/// `fields` are those that no other parameter has.
pub fn create(
    base: &Url,
    project: &str,
    kind: &str,
    title: &str,
    description: Option<&str>,
    mut fields: Map<String, Value>,
) -> Request {
    fields.extend([
        ("project".to_owned(), json!({"key": project})),
        ("issuetype".to_owned(), json!({"name": kind})),
        ("summary".to_owned(), json!(title)),
    ]);
    if let Some(description) = description {
        fields.insert("description".to_owned(), json!(description));
    }
    Request::post(below(base, &["rest", "api", "2", "issue"]), json!({"fields": fields}))
}

pub fn comment(base: &Url, key: &str, body: &str) -> Request {
    Request::post(below(base, &["rest", "api", "2", "issue", key, "comment"]), json!({"body": body}))
}

/// The issue, and its description as it is, for a change of it.
pub fn old_issue(client: &Client<'_>, key: &str) -> Result<(Value, Old), Failure> {
    let issue = show(client, key)?;
    let old = Old {
        name: format!("issue {key} {}", text(&issue["fields"]["summary"])),
        url: client.url(&["browse", key]),
        body: description(&issue).to_owned(),
        format: change::WIKI,
        loss: loss(&issue, description(&issue)),
    };
    Ok((issue, old))
}

/// What goes with an issue that is deleted.
pub fn goes_with(issue: &Value) -> String {
    format!("Comments that go with it: {}, attachments: {}", comments(issue).1, attachments(issue).len())
}

/// The attachments of the issue and all its texts, but the description or the comment `without` that is about to change.
pub fn contents(base: &Url, issue: &Value, without: Option<Without<'_>>) -> Result<Contents, Failure> {
    let (shown, total) = comments(issue);
    if (shown.len() as u64) < total {
        let problem = format!("the server gave {} of {total} comments of the issue", shown.len());
        let message = format!("{problem}, so it is not known which images are unused; nothing was changed");
        return Err(Failure::new(Failure::OTHER, message));
    }
    let attachment = |attachment: &Value| {
        let id = attachment["id"].as_str()?;
        let url = below(base, &["rest", "api", "2", "attachment", id]);
        Some(Attachment { url, name: attachment["filename"].as_str()?.to_owned() })
    };
    // Any field can have a text that shows an image.
    let mut fields = issue["fields"].clone();
    fields["attachment"].take();
    match without {
        Some(Without::Description) => drop(fields["description"].take()),
        Some(Without::Comment(id)) => {
            if let Some(comments) = fields["comment"]["comments"].as_array_mut() {
                comments.retain(|comment| comment["id"] != id);
            }
        }
        None => {}
    }
    Ok(Contents { attachments: attachments(issue).iter().filter_map(attachment).collect(), texts: fields.to_string() })
}

pub enum Without<'a> {
    Description,
    Comment(&'a str),
}

pub fn issue_url(base: &Url, key: &str) -> Url {
    below(base, &["rest", "api", "2", "issue", key])
}

pub fn comment_url(base: &Url, key: &str, id: &str) -> Url {
    below(base, &["rest", "api", "2", "issue", key, "comment", id])
}

/// The issue, and a comment on it as it is, for a change of that.
pub fn old_comment(client: &Client<'_>, key: &str, id: &str) -> Result<(Value, Old), Failure> {
    let (comment, issue) = (show_comment(client, key, id)?, show(client, key)?);
    let body = comment["body"].as_str().unwrap_or_default();
    let old = Old {
        name: format!("comment {id} on {key}"),
        url: comment_link(client.base, key, id),
        body: body.to_owned(),
        format: change::WIKI,
        loss: loss(&issue, body),
    };
    Ok((issue, old))
}

/// What Markdown cannot hold of `wiki`, a text of the issue.
fn loss(issue: &Value, wiki: &str) -> Option<String> {
    let lost = wiki_to_markdown(wiki, &attachment_names(issue), &|_| None).lost;
    (!lost.is_empty()).then(|| lost.to_string())
}

pub fn update(base: &Url, key: &str, description: &str) -> Request {
    Request::put(issue_url(base, key), json!({"fields": {"description": description}}))
}

/// Without a visibility here, the comment keeps the one that it has.
pub fn update_comment(base: &Url, key: &str, id: &str, body: &str) -> Request {
    Request::put(comment_url(base, key, id), json!({"body": body}))
}

pub fn attachments_url(base: &Url, key: &str) -> Url {
    below(base, &["rest", "api", "2", "issue", key, "attachments"])
}

/// The images that the issue does not have. What has the same name has the same content.
pub fn missing<'a>(client: &Client<'_>, key: &str, images: &'a [Image]) -> Result<Vec<&'a Image>, Failure> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    let issue = with_attachments(client, key)?;
    let has = |image: &Image| attachments(&issue).iter().any(|known| known["filename"] == image.name.as_str());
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
    format!("comment {id} on {key}\n{}", comment_link(base, key, id))
}

/// What a browser shows the comment at.
fn comment_link(base: &Url, key: &str, id: &str) -> Url {
    let mut url = below(base, &["browse", key]);
    url.query_pairs_mut().append_pair("focusedCommentId", id);
    url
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
