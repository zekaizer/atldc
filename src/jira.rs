use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dc_markup::{Image, is_user, wiki_to_markdown};
use serde_json::{Map, Value, json};
use url::Url;

use crate::attachments::composed;
use crate::change::{self, Attachment, Contents, Old, Steps};
use crate::http::{Client, Failure, Request, below};
use crate::parts::{Long, cut};
use crate::save::{self, Text};
use crate::theme;
use crate::{fields, worklog};

/// The key in `target`, which is a key or the URL of an issue.
pub fn key(target: &str) -> Result<String, Failure> {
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
        .ok_or_else(|| Failure::refused(format!("{target:?} is not an issue key such as PROJ-123, or its URL")))
}

pub fn is_key(text: &str) -> bool {
    text.split_once('-').is_some_and(|(project, number)| {
        !project.is_empty()
            && project.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The id and the name of a field that a search shows.
pub type Column = (String, String);

/// The fields for the names and ids in `wanted`, also for those of JQL and the help, or the usual ones if it has none.
/// Those that a search always shows are left out.
pub fn columns(client: &Client<'_>, wanted: &[String]) -> Result<Vec<Column>, Failure> {
    if wanted.is_empty() {
        return Ok([("status", "Status"), ("assignee", "Assignee")].map(|(id, name)| (id.into(), name.into())).into());
    }
    // A search ignores a field that it does not know.
    let known = client.any(&["rest", "api", "2", "field"], &[])?;
    let known = known.as_array().map_or(&[][..], Vec::as_slice);
    let mut found = Vec::new();
    for wanted in wanted.iter().map(|wanted| wanted.trim()) {
        found.push(column(client, known, wanted)?);
    }
    found.retain(|(id, _)| !["issuekey", "summary"].contains(&id.as_str()));
    Ok(found)
}

fn column(client: &Client<'_>, known: &[Value], wanted: &str) -> Result<Column, Failure> {
    let wanted_lower = wanted.to_lowercase();
    let is_same = |name: &Value| name.as_str().is_some_and(|name| name.to_lowercase() == wanted_lower);
    let jql = |field: &Value| field["clauseNames"].as_array().is_some_and(|names| names.iter().any(is_same));
    let other =
        |field: &Value| fields::is_called(&text(&field["id"]), &field["name"], &field["schema"]["custom"], wanted);
    // As in JQL, `priority` is the field of Jira itself, whatever other field has this name.
    let ways: [&dyn Fn(&Value) -> bool; 4] =
        [&|field| is_same(&field["id"]), &|field| is_same(&field["name"]), &jql, &other];
    let found = ways.iter().map(|is| known.iter().filter(|field| is(field)).collect::<Vec<_>>());
    match found.into_iter().find(|found| !found.is_empty()).as_deref() {
        Some([field]) => Ok((text(&field["id"]), text(&field["name"]))),
        Some(several) => {
            let ids: Vec<_> = several.iter().map(|field| text(&field["id"])).collect();
            Err(Failure::refused(format!("several fields have the name {wanted:?}; give the id: {}", ids.join(", "))))
        }
        None => {
            let is_like = |name: &String| {
                let name = name.to_lowercase();
                !wanted.is_empty() && (name.contains(&wanted_lower) || wanted_lower.contains(&name))
            };
            let like: Vec<_> = known.iter().map(|field| text(&field["name"])).filter(is_like).collect();
            let advice = match like.len().saturating_sub(MOST_VALUES) {
                _ if like.is_empty() => "read issue show prints those of an issue".to_owned(),
                0 => format!("similar names: {}", like.join(", ")),
                more => format!("similar names: {}, and {more} more", like[..MOST_VALUES].join(", ")),
            };
            let message = format!("server {} has no field {wanted:?}; {advice}", client.server);
            Err(Failure::new(Failure::NOT_FOUND, message))
        }
    }
}

pub fn search(client: &Client<'_>, jql: &str, limit: u32, columns: &[Column]) -> Result<Value, Failure> {
    let fields: Vec<_> = ["summary"].into_iter().chain(columns.iter().map(|(id, _)| id.as_str())).collect();
    let (limit, fields) = (limit.to_string(), fields.join(","));
    let query = [("jql", jql), ("maxResults", &limit), ("fields", &fields), ("expand", "names")];
    client.get(&["rest", "api", "2", "search"], &query, "issues")
}

pub fn search_text(client: &Client<'_>, found: &Value, limit: u32, columns: &[Column]) -> String {
    let issues = found["issues"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = crate::count(issues.len(), &found["total"], limit, &found["maxResults"], "issue", client.server);
    if !issues.is_empty() {
        let names: String = columns.iter().map(|(_, name)| format!("{} | ", name.to_uppercase())).collect();
        out += &format!("KEY | {names}SUMMARY\n");
    }
    for issue in issues {
        let fields = &issue["fields"];
        out += &format!("{} | ", or_dash(&issue["key"]));
        for (id, _) in columns {
            out += &format!("{} | ", field_text(id, &fields[id]).map_or("-".to_owned(), |value| cut(&value, 0)));
        }
        out += &format!("{}\n", or_dash(&fields["summary"]));
    }
    out
}

pub fn show(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key], &[("expand", "names,schema,transitions")], "key")
}

/// The issue `key` with its links to web pages, or the reason why the server does not give them. In Jira these are no field,
/// but `read` shows them as one.
/// If `only` names the watchers, it has them too, and not their number alone.
pub fn show_with_web_links(client: &Client<'_>, key: &str, only: &[String]) -> Result<Value, Failure> {
    let mut issue = show(client, key)?;
    // An issue that was moved has another key than the one that was asked for.
    let links = web_links(client, &text(&issue["key"])).or_else(|failure| match failure.status {
        // The issue is there, and what is wrong with its links must not hide it. With 403 the server has them turned off.
        Some(_) => Ok(Value::String(failure.message)),
        None => Err(failure),
    })?;
    issue["names"][WEB_LINKS] = json!("Web Links");
    issue["fields"][WEB_LINKS] = links;
    let watchers_name = &issue["names"][fields::WATCHERS];
    if only.iter().any(|wanted| fields::is_called(fields::WATCHERS, watchers_name, &Value::Null, wanted)) {
        issue["fields"][fields::WATCHERS]["watchers"] = watchers(client, &text(&issue["key"]))?;
    }
    Ok(issue)
}

/// The users who watch the issue `key`.
pub fn watchers(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    let mut found = client.get(&["rest", "api", "2", "issue", key, "watchers"], &[], "watchers")?;
    Ok(found["watchers"].take())
}

/// The name that the REST API has for them.
const WEB_LINKS: &str = "remotelink";

/// The links of the issue `key` to web pages.
pub fn web_links(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.any(&["rest", "api", "2", "issue", key, WEB_LINKS], &[])
}

pub fn web_links_url(base: &Url, key: &str) -> Url {
    below(&issue_url(base, key), &[WEB_LINKS])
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
pub const TEXT: &str = "com.atlassian.jira.plugin.system.customfieldtypes:textarea";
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
    let kinds = client.all(&path, &[], "values");
    // Jira gives no reason if there is no such project.
    let kinds = kinds.map_err(|failure| failure.and(&format!("asked for the issue types of project {project}")))?;
    let Some(found) = kinds.iter().find(|known| known["name"] == kind) else {
        let names: Vec<_> = kinds.iter().map(|known| text(&known["name"])).collect();
        let message = format!("project {project} has no issue type {kind:?} for you; it has: {}", names.join(", "));
        return Err(Failure::new(Failure::NOT_FOUND, message));
    };
    client.all(&[&path[..], &[&text(&found["id"])]].concat(), &[], "values").map(Value::Array)
}

/// Fields of a new issue that `issue create` has an option for.
pub const WITH_OPTION: [(&str, &str); 5] = [
    ("project", "--project"),
    ("issuetype", "--type"),
    ("summary", "--title"),
    ("description", "--body-file"),
    ("parent", "--parent"),
];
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
pub fn values(allowed: &Value) -> Option<String> {
    let all = allowed.as_array().filter(|all| !all.is_empty())?;
    let shown = all.iter().take(MOST_VALUES).map(|value| {
        let shown = plain(value).unwrap_or_default();
        values(&value["children"]).map_or(shown.clone(), |children| format!("{shown} ({children})"))
    });
    let shown = shown.collect::<Vec<_>>().join(", ");
    let more = all.len().saturating_sub(MOST_VALUES);
    Some(if more == 0 { shown } else { format!("{shown}, and {more} more in --json") })
}

pub fn text(value: &Value) -> String {
    one_line(value.as_str().unwrap_or_default())
}

/// `text` without what would start a line, or command a terminal.
pub fn one_line(text: &str) -> String {
    text.replace(|c: char| c.is_control() || LINE_ENDS.contains(&c), " ")
}

/// The ends of a line and of a paragraph in Unicode. Markdown has them as text, but a reader can take them for a line break.
const LINE_ENDS: [char; 2] = ['\u{2028}', '\u{2029}'];

/// `plain`, or a dash if there is nothing.
pub fn or_dash(value: &Value) -> String {
    plain(value).unwrap_or_else(|| "-".to_owned())
}

/// The wiki markup of a comment.
fn wiki_of(comment: &Value) -> &str {
    comment["body"].as_str().unwrap_or_default()
}

fn description(issue: &Value) -> &str {
    issue["fields"]["description"].as_str().unwrap_or_default()
}

/// The title and the URL of the issue.
pub fn head(client: &Client<'_>, issue: &Value) -> String {
    let (key, summary) = (text(&issue["key"]), text(&issue["fields"]["summary"]));
    format!("{key} {summary}\n{} (server {})\n\n", client.url(&["browse", &key]), client.server)
}

/// Fails if `issue` lacks one of the fields in `only`, which has names and ids.
pub fn refuse_unknown(issue: &Value, only: &[String]) -> Result<(), Failure> {
    let known = |wanted: &str| {
        let mut names = issue["names"].as_object().into_iter().flatten();
        names.any(|(id, name)| fields::is_called(id, name, &issue["schema"][id]["custom"], wanted))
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
        let kind = &issue["schema"][id]["custom"];
        if !only.is_empty() {
            let is_apart = ["description", "comment"].contains(&id);
            return !is_apart && only.iter().any(|wanted| fields::is_called(id, name, kind, wanted));
        }
        !APART.contains(&id) && !kind.as_str().is_some_and(|kind| INTERNAL.contains(&kind))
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
    let reachable = reachable(&issue["transitions"]);
    let mut bodies: Vec<_> = wiki(&fields["description"]).map(|wiki| ("Description", wiki)).into_iter().collect();
    for (_, name, id) in names {
        let is_wiki = id == "environment" || issue["schema"][id]["custom"] == TEXT;
        if let Some(wiki) = wiki(&fields[id]).filter(|_| is_wiki) {
            bodies.push((name, wiki));
        } else if let Some(value) = field_text(id, &fields[id]).filter(|_| !is_wiki) {
            out += &format!("{name}: {value}\n");
        } else if !only.is_empty() {
            out += &format!("{name}: -\n");
        }
        if let Some(reachable) = reachable.as_ref().filter(|_| id == "status") {
            out += &format!("Can go to: {reachable}\n");
        }
    }
    (out, bodies)
}

/// Where `transitions` go to. `None` if there are none.
pub fn reachable(transitions: &Value) -> Option<String> {
    let all: Vec<_> = transitions.as_array()?.iter().map(|one| (way(one), one["id"].clone())).collect();
    Some(fields::distinct(&all).join(", ")).filter(|all| !all.is_empty())
}

/// The status that `transition` goes to, with the name of the transition if that is another one.
pub fn way(transition: &Value) -> String {
    let (name, status) = (text(&transition["name"]), text(&transition["to"]["name"]));
    if name.eq_ignore_ascii_case(&status) { status } else { format!("{status} ({name})") }
}

/// A list in an answer of Jira, which can lack some of it.
pub struct Listed<'a> {
    pub given: &'a [Value],
    /// How many there are, also those that the answer lacks.
    pub total: u64,
}

impl<'a> Listed<'a> {
    /// The list that `found` has in `name`, beside its total.
    pub fn of(found: &'a Value, name: &str) -> Self {
        let given = found[name].as_array().map_or(&[][..], Vec::as_slice);
        Self { given, total: found["total"].as_u64().unwrap_or(given.len() as u64) }
    }

    /// How many the answer lacks.
    pub fn missing(&self) -> u64 {
        self.total.saturating_sub(self.given.len() as u64)
    }
}

fn comments(issue: &Value) -> Listed<'_> {
    Listed::of(&issue["fields"]["comment"], "comments")
}

pub fn show_text(client: &Client<'_>, issue: &Value, only: &[String]) -> Long {
    let (mut out, bodies) = fields_text(issue, only);
    let names = attachment_names(issue);
    for (name, wiki) in bodies {
        let (format, body) = quoted(wiki, &names);
        out += &format!("\n{name} ({format}):\n{body}\n");
    }
    let comments = comments(issue);
    out += &format!("\nComments: {}, every line of a body starts with >\n", comments.total);
    for comment in comments.given {
        let (format, body) = quoted(wiki_of(comment), &names);
        out += &format!("\n{} ({format})\n{body}\n", origin(comment));
    }
    Long { what: "issue", head: head(client, issue), body: out, markdown: true }
}

/// What `wiki` is shown in, and `wiki` in it, as a quote. `names` are those of the attachments of the issue.
pub fn quoted(wiki: &str, names: &[&str]) -> (String, String) {
    let markdown = wiki_to_markdown(wiki, names, &|_| None, &theme::MARKUP);
    (save::format(&markdown), quote(&markdown.text))
}

/// The id of the comment, who made it and when, and the hash of its body.
fn origin(comment: &Value) -> String {
    let [id, created] = [&comment["id"], &comment["created"]].map(text);
    let hash = crate::body_hash(wiki_of(comment));
    format!("[{id}] {}, {created}, body hash {hash}", or_dash(&comment["author"]))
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
pub fn with_attachments(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key], &[("fields", "attachment")], "key")
}

/// The issue `key` with its title and its attachments only.
pub fn attached(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key], &[("fields", "summary,attachment")], "key")
}

/// What is attached to the issue, from the oldest to the newest. Jira gives it in no order.
pub fn by_age(issue: &Value) -> Vec<&Value> {
    let mut all: Vec<_> = attachments(issue).iter().collect();
    all.sort_by_key(|attachment| attachment["id"].as_str().and_then(|id| id.parse::<u64>().ok()));
    all
}

pub fn attachments_text(client: &Client<'_>, issue: &Value) -> Long {
    let attached = by_age(issue);
    let mut out = format!("Attachments: {}\n", attached.len());
    if !attached.is_empty() {
        out += "TYPE | BYTES | ID | ADDED | NAME\n";
    }
    for attachment in attached {
        let [kind, id, name] = [&attachment["mimeType"], &attachment["id"], &attachment["filename"]].map(or_dash);
        out += &format!("{kind} | {} | {id} | {} | {name}\n", attachment["size"], added(attachment));
    }
    Long { what: "list of attachments", head: head(client, issue), body: out, markdown: false }
}

/// When the attachment was made, and by whom.
pub fn added(attachment: &Value) -> String {
    format!("{}, {}", text(&attachment["created"]), or_dash(&attachment["author"]))
}

/// The newest attachment with the name `wanted`, and the older ones. If there is none, that with the id `wanted`, or with
/// both as in `a.log (9)`. Refuses what is the name of one and the id of another. A name in another Unicode form counts if
/// the issue has none in that of `wanted`.
pub fn named<'a>(issue: &'a Value, wanted: &str) -> Result<(&'a Value, Vec<&'a Value>), Failure> {
    let all = by_age(issue);
    let full = |one: &Value| format!("{} ({})", text(&one["filename"]), text(&one["id"]));
    let is_wanted = |name: &str| composed(name) == composed(wanted);
    let in_its_form = all.iter().any(|one| one["filename"] == wanted);
    let has_name = |one: &Value| {
        let name = one["filename"].as_str().unwrap_or_default();
        if in_its_form { name == wanted } else { is_wanted(name) }
    };
    let has_id = |one: &Value| one["id"] == wanted || is_wanted(&full(one));
    let mut found: Vec<_> = all.iter().copied().filter(|one| has_name(one) || has_id(one)).collect();
    if found.len() > 1 && found.iter().any(|one| has_id(one)) {
        let found: Vec<_> = found.iter().map(|one| format!("\"{}\"", full(one))).collect();
        return Err(Failure::refused(format!(
            "{wanted:?} is the name and the id of different attachments of issue {}; give one of these: {}",
            text(&issue["key"]),
            found.join(", ")
        )));
    }
    let newest = found.pop().ok_or_else(|| {
        let names: Vec<_> = all.iter().map(|one| full(one)).collect();
        let known = if names.is_empty() { "none".to_owned() } else { fields::listed(&names, ", ") };
        let message = format!("issue {} has no attachment {wanted:?}; it has: {known}", text(&issue["key"]));
        Failure::new(Failure::NOT_FOUND, message)
    })?;
    Ok((newest, found))
}

/// Writes the attachment `wanted`, which is a name or an id, to `file` as it is.
pub fn save_attachment(client: &Client<'_>, key: &str, wanted: &str, file: &Path) -> Result<String, Failure> {
    let issue = attached(client, key)?;
    let (found, others) = named(&issue, wanted)?;
    let [name, id] = [&found["filename"], &found["id"]].map(text);
    let size = found["size"].as_u64().unwrap_or_default();
    // Jira goes by the id, and refuses a URL with some of the names that an attachment can have.
    let url = client.url(&["secure", "attachment", &id, "file"]);
    save::original(file, |write| client.copy(&url, size, write))
        .map_err(|failure| failure.and(&format!("the attachment {name} was not saved")))?;
    let (kind, added) = (or_dash(&found["mimeType"]), added(found));
    let others: Vec<_> = others.iter().map(|other| text(&other["id"])).collect();
    let note = if others.is_empty() {
        String::new()
    } else {
        format!("Others with this name, by id: {}\n", others.join(", "))
    };
    Ok(format!(
        "Attachment {name} on issue {key} (server {})\n\nId: {id}\nType: {kind}\nAdded: {added}\n{note}\n\
         File ({size} bytes): saved to {}\n",
        client.server,
        file.display()
    ))
}

/// The issue `key` with its title only.
pub fn with_summary(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    client.get(&["rest", "api", "2", "issue", key], &[("fields", "summary")], "key")
}

fn comment_head(client: &Client<'_>, key: &str, comment: &Value) -> String {
    let [id, created, updated] = [&comment["id"], &comment["created"], &comment["updated"]].map(text);
    let mut out =
        format!("Comment {id} on {key}\n{} (server {})\n\n", comment_link(client.base, key, &id), client.server);
    out += &format!("Author: {}, {created}\n", or_dash(&comment["author"]));
    if updated != created {
        out += &format!("Updated: {updated}, {}\n", or_dash(&comment["updateAuthor"]));
    }
    let visibility = &comment["visibility"];
    if visibility.is_object() {
        out += &format!("Visible to: {} {}\n", text(&visibility["type"]), text(&visibility["value"]));
    }
    out + &format!("Body hash: {}\n", crate::body_hash(wiki_of(comment)))
}

pub fn comment_text(client: &Client<'_>, key: &str, comment: &Value) -> Result<Long, Failure> {
    let issue = with_attachments(client, key)?;
    let markdown = wiki_to_markdown(wiki_of(comment), &attachment_names(&issue), &|_| None, &theme::MARKUP);
    let head = format!("{}\nBody ({}):\n", comment_head(client, key, comment), save::format(&markdown));
    Ok(Long { what: "comment", head, body: markdown.text + "\n", markdown: true })
}

pub fn save_comment(client: &Client<'_>, key: &str, comment: &Value, file: &Path) -> Result<String, Failure> {
    let issue = with_attachments(client, key)?;
    let names = attachment_names(&issue);
    let body = to_save("Body".to_owned(), file.to_owned(), wiki_of(comment), &names);
    let saved = save_texts(client, &issue, file, &[body])?;
    Ok(comment_head(client, key, comment) + &saved)
}

/// A text of the issue to save. `names` are those of its attachments.
fn to_save<'a>(what: String, file: PathBuf, wiki: &'a str, names: &'a [&'a str]) -> Text<'a> {
    Text { what, file, convert: Box::new(|image| Ok(wiki_to_markdown(wiki, names, image, &theme::MARKUP))) }
}

/// Writes `texts`, which are texts of the issue, beside `file`.
fn save_texts(client: &Client<'_>, issue: &Value, file: &Path, texts: &[Text<'_>]) -> Result<String, Failure> {
    let key = text(&issue["key"]);
    let download = |name: &str| {
        // Jira shows the last of the attachments with one name.
        let named = attachments(issue).iter().filter(|attachment| attachment["filename"] == name);
        let id = named.filter_map(|attachment| attachment["id"].as_str()?.parse::<u64>().ok()).max();
        let none = || Failure::new(Failure::NOT_FOUND, format!("issue {key} has no attachment {name}"));
        client.download(&client.url(&["secure", "attachment", &id.ok_or_else(none)?.to_string(), name]))
    };
    save::save(file.parent().unwrap_or(Path::new("")), texts, download)
}

/// Writes the description to `file`, and with `with_comments` each comment to a file beside it, and says what the other
/// fields are.
pub fn save(
    client: &Client<'_>,
    issue: &Value,
    only: &[String],
    file: &Path,
    with_comments: bool,
) -> Result<String, Failure> {
    let key = text(&issue["key"]);
    let names = attachment_names(issue);
    let description = wiki(&issue["fields"]["description"]);
    let mut texts: Vec<_> =
        description.map(|wiki| to_save("Description".to_owned(), file.to_owned(), wiki, &names)).into_iter().collect();
    let comments = comments(issue);
    for comment in comments.given.iter().filter(|_| with_comments) {
        let file = comment_file(file, comment)?;
        save::check(&file)?;
        texts.push(to_save(origin(comment), file, wiki_of(comment), &names));
    }
    if texts.is_empty() {
        let comments = if with_comments { " and no comments" } else { "" };
        let message = format!("issue {key} has no description{comments}, so nothing was saved");
        return Err(Failure::new(Failure::OTHER, message));
    }
    let saved = save_texts(client, issue, file, &texts)?;

    let (mut out, bodies) = fields_text(issue, only);
    for (name, _) in &bodies[usize::from(description.is_some())..] {
        out += &format!("{name}: not shown with --save\n");
    }
    if description.is_none() {
        out += &format!("Description: -, so {} was not made\n", file.display());
    }
    let (total, missing) = (comments.total, comments.missing());
    let note = match (with_comments, total) {
        (_, 0) => String::new(),
        (false, _) => ", not saved without --with-comments".to_owned(),
        (true, _) if missing > 0 => format!(", but the server did not give {missing} of them"),
        (true, _) => String::new(),
    };
    out += &format!("Comments: {total}{note}\n");
    Ok(head(client, issue) + &out + &saved)
}

/// The file for a comment beside `file`, which is that of the description.
fn comment_file(file: &Path, comment: &Value) -> Result<PathBuf, Failure> {
    let id = comment["id"].as_str().filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    let id =
        id.ok_or_else(|| Failure::new(Failure::OTHER, "the server gave a comment without a valid id".to_owned()))?;
    let mut name = file.file_stem().unwrap_or_default().to_owned();
    name.push(format!("-comment-{id}.md"));
    Ok(file.with_file_name(name))
}

fn attachments(issue: &Value) -> &[Value] {
    issue["fields"]["attachment"].as_array().map_or(&[], Vec::as_slice)
}

pub fn attachment_names(issue: &Value) -> Vec<&str> {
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
    Request::post(below(&issue_url(base, key), &["comment"]), json!({"body": body}))
}

/// What a message calls the issue.
pub fn name(issue: &Value) -> String {
    format!("issue {} {}", text(&issue["key"]), text(&issue["fields"]["summary"]))
}

/// The issue, and its description as it is, for a change of it.
pub fn old_issue(client: &Client<'_>, key: &str) -> Result<(Value, Old), Failure> {
    let issue = show(client, key)?;
    let (loss, users) = held(&issue, description(&issue));
    let old = Old {
        name: name(&issue),
        url: client.url(&["browse", key]),
        body: description(&issue).to_owned(),
        format: change::WIKI,
        loss,
        removed: None,
        broken_links: BTreeSet::new(),
        users,
    };
    Ok((issue, old))
}

/// What goes with an issue that is deleted.
pub fn goes_with(issue: &Value) -> String {
    format!("Comments that go with it: {}, attachments: {}", comments(issue).total, attachments(issue).len())
}

/// The attachments of the issue and all its texts.
pub fn contents(client: &Client<'_>, issue: &Value) -> Result<Contents, Failure> {
    let incomplete = |Listed { given, total }: Listed<'_>, what: &str| {
        let problem = format!("the server gave {} of {total} {what} of the issue", given.len());
        let message = format!("{problem}, so it is not known which images are unused; nothing was changed");
        Failure::new(Failure::OTHER, message)
    };
    let comments = comments(issue);
    if comments.missing() > 0 {
        return Err(incomplete(comments, "comments"));
    }
    let attachment = |attachment: &Value| {
        let id = attachment["id"].as_str()?;
        Some(Attachment { url: attachment_url(client.base, id), name: attachment["filename"].as_str()?.to_owned() })
    };
    let mut texts: Vec<_> = comments.given.iter().map(|comment| wiki_of(comment).to_owned()).collect();
    texts.push(description(issue).to_owned());
    // Any other field can have a text that shows an image too.
    let mut others = issue["fields"].clone();
    for id in ["attachment", "comment", "description"] {
        others[id].take();
    }
    // An issue has its first 20 work logs only.
    if worklog::entries(&others["worklog"]).missing() > 0 {
        others["worklog"] = worklog::get(client, &text(&issue["key"]))?;
        let logs = worklog::entries(&others["worklog"]);
        if logs.missing() > 0 {
            return Err(incomplete(logs, "work logs"));
        }
    }
    texts.push(others.to_string());
    Ok(Contents { attachments: attachments(issue).iter().filter_map(attachment).collect(), texts })
}

pub fn issue_url(base: &Url, key: &str) -> Url {
    below(base, &["rest", "api", "2", "issue", key])
}

pub fn comment_url(base: &Url, key: &str, id: &str) -> Url {
    below(&issue_url(base, key), &["comment", id])
}

/// The issue, and a comment on it as it is, for a change of that.
pub fn old_comment(client: &Client<'_>, key: &str, id: &str) -> Result<(Value, Old), Failure> {
    let issue = show(client, key)?;
    let body = match comments(&issue).given.iter().find(|comment| comment["id"] == id) {
        Some(comment) => wiki_of(comment).to_owned(),
        // The issue has all that the user can see, so this answer says what is wrong.
        None => wiki_of(&show_comment(client, key, id)?).to_owned(),
    };
    let (loss, users) = held(&issue, &body);
    let old = Old {
        name: format!("comment {id} on {key}"),
        url: comment_link(client.base, key, id),
        loss,
        removed: None,
        broken_links: BTreeSet::new(),
        users,
        body,
        format: change::WIKI,
    };
    Ok((issue, old))
}

/// What Markdown cannot hold of `wiki`, a text of the issue, and who it mentions.
fn held(issue: &Value, wiki: &str) -> (Option<String>, BTreeSet<String>) {
    let markdown = wiki_to_markdown(wiki, &attachment_names(issue), &|_| None, &theme::MARKUP);
    ((!markdown.lost.is_empty()).then(|| markdown.lost.to_string()), markdown.users)
}

/// Refuses if the server lacks one of the users that a text is to mention: it would take the text and tell nobody.
pub fn refuse_unknown_users<'a>(
    client: &Client<'_>,
    users: impl IntoIterator<Item = &'a String>,
) -> Result<(), Failure> {
    for name in users {
        user(client, name).map_err(|failure| {
            let failure = if failure.code == Failure::REFUSED { failure.and(&no_mention(name)) } else { failure };
            failure.and("nothing was sent")
        })?;
        if !is_user(name) {
            return Err(Failure::refused(format!("{}; nothing was sent", cannot_mention(name))));
        }
    }
    Ok(())
}

/// How to keep the text of a mention that is refused.
pub fn no_mention(name: &str) -> String {
    format!("\\[~{name}] mentions nobody and stays text")
}

/// Of a user that the server has, for whose name `is_user` says no.
pub fn cannot_mention(name: &str) -> String {
    format!("[~{name}] cannot mention the user {name:?}, as the name has a sign that no mention can have")
}

/// A refusal of a user names at most this many that match.
pub const MOST_USERS: &str = "10";

/// The user with this name. Refuses one that the server does not have, with those that match.
pub fn user(client: &Client<'_>, name: &str) -> Result<Value, Failure> {
    let path = ["rest", "api", "2", "user"];
    match client.get(&path, &[("username", name)], "name") {
        Err(failure) if failure.status == Some(404) => {
            let query = [("username", name), ("maxResults", MOST_USERS)];
            let found = client.any(&[&path[..], &["search"]].concat(), &query)?;
            let found = plain(&found).map_or(String::new(), |found| format!("; users that match: {found}"));
            Err(Failure::refused(format!("there is no user {name:?}{found}")))
        }
        user => user,
    }
}

pub fn update(base: &Url, key: &str, description: &str) -> Request {
    Request::put(issue_url(base, key), json!({"fields": {"description": description}}))
}

/// What the API of the boards can put an issue in.
#[derive(Clone, Copy, PartialEq)]
pub enum OnBoard {
    Sprint,
    Epic,
}

/// Moves the issue `key` to the sprint or the epic `place`. With null it goes to the backlog, or out of its epic. `key` must
/// be as the server gives it.
pub fn by_board(base: &Url, key: &str, kind: OnBoard, place: &Value) -> Request {
    let place = plain(place);
    let place = match (kind, &place) {
        (OnBoard::Epic, epic) => vec!["epic", epic.as_deref().unwrap_or("none")],
        (OnBoard::Sprint, Some(sprint)) => vec!["sprint", sprint],
        (OnBoard::Sprint, None) => vec!["backlog"],
    };
    let url = below(base, &[&["rest", "agile", "1.0"], &place[..], &["issue"]].concat());
    Request::act(url, json!({"issues": [key]}), Value::is_null)
}

/// Puts `issue` right before or after `next`. `other` is the issue that the caller gave the place by, which stays there.
pub fn rank(base: &Url, issue: &Value, is_before: bool, next: &Value, other: &Value) -> Result<Steps, Failure> {
    if issue["key"] == other["key"] {
        return Err(Failure::refused(format!("{} cannot be ranked by itself", name(issue))));
    }
    let (word, place) = if is_before { ("before", "rankBeforeIssue") } else { ("after", "rankAfterIssue") };
    let line = format!("Rank: {word} {} {}\n", text(&next["key"]), text(&next["fields"]["summary"]));
    let url = below(base, &["rest", "agile", "1.0", "issue", "rank"]);
    let request = Request::put(url, json!({"issues": [issue["key"]], place: next["key"]}));
    let key = text(&issue["key"]);
    Ok(Steps { name: name(issue), url: below(base, &["browse", &key]), steps: vec![(line, request)] })
}

/// Without a visibility here, the comment keeps the one that it has.
pub fn update_comment(base: &Url, key: &str, id: &str, body: &str) -> Request {
    Request::put(comment_url(base, key, id), json!({"body": body}))
}

/// Where a DELETE of the attachment goes.
pub fn attachment_url(base: &Url, id: &str) -> Url {
    below(base, &["rest", "api", "2", "attachment", id])
}

pub fn attachments_url(base: &Url, key: &str) -> Url {
    below(&issue_url(base, key), &["attachments"])
}

/// The images that the issue does not have. What has the same name has the same content.
pub fn missing<'a>(issue: &Value, images: &'a [Image]) -> Vec<&'a Image> {
    let has = |image: &Image| attachments(issue).iter().any(|known| known["filename"] == image.name.as_str());
    images.iter().filter(|image| !has(image)).collect()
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

/// Fields with a time in seconds. The history has it as a text.
const TIMES: [&str; 6] = [
    "timeoriginalestimate",
    "timeestimate",
    "timespent",
    "aggregatetimeoriginalestimate",
    "aggregatetimeestimate",
    "aggregatetimespent",
];

/// `plain` for the field `id`, which can be a time.
pub fn field_text(id: &str, value: &Value) -> Option<String> {
    let time = TIMES.contains(&id).then(|| hours(value)).flatten();
    time.or_else(|| plain(value))
}

/// A number of seconds in hours and minutes. It has no days, as the server decides how many hours one has.
pub fn hours(seconds: &Value) -> Option<String> {
    let seconds = seconds.as_u64().or_else(|| seconds.as_str()?.parse().ok())?;
    let parts = [(seconds / 3600, "h"), (seconds / 60 % 60, "m"), (seconds % 60, "s")];
    let parts: Vec<_> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n}{unit}")).collect();
    Some(if parts.is_empty() { "0m".to_owned() } else { parts.join(" ") })
}

/// A field value as one would read it, in one line. `None` if the field is empty.
pub fn plain(value: &Value) -> Option<String> {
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

/// Jira sends a sprint as the text that Java makes of the object.
const SPRINT: &str = "com.atlassian.greenhopper.service.sprint.Sprint@";

fn sprint(text: &str) -> Option<String> {
    let (_, parts) = text.split_once('[')?;
    // Jira 9.12 starts with the id and has the goal, which can be any text, after the name. Jira 10.3 sorts the parts, so
    // that the goal comes before the name.
    let (name, state) = if parts.starts_with("id=") {
        let (_, rest) = parts.split_once(",state=")?;
        let (state, rest) = rest.split_once(",name=")?;
        (rest.split_once(",startDate=")?.0, state)
    } else {
        let (rest, state) = parts.rsplit_once(",state=")?;
        let (_, name) = rest.rsplit_once(",name=")?;
        (name.rsplit_once(",rapidViewId=")?.0, state.split_once(',')?.0)
    };
    Some(format!("{name} ({state})"))
}

fn object(value: &Value) -> Option<String> {
    let text = |name: &str| value[name].as_str();
    for (direction, issue) in [("outward", "outwardIssue"), ("inward", "inwardIssue")] {
        if value[issue].is_object() {
            return Some(format!("{} {}", value["type"][direction].as_str()?, object(&value[issue])?));
        }
    }
    if let Some(url) = value["object"]["url"].as_str() {
        let title = value["object"]["title"].as_str().filter(|title| *title != url);
        let before: String = [text("relationship"), title].iter().flatten().map(|part| format!("{part} ")).collect();
        return Some(format!("{before}<{url}>"));
    }
    if value["watchers"].is_array() {
        return Some(or_dash(&value["watchers"]));
    }
    if let Some(shown) = text("displayName") {
        return Some(text("name").map_or(shown.to_owned(), |name| format!("{shown} ({name})")));
    }
    if let (Some(key), Some(summary)) = (text("key"), value["fields"]["summary"].as_str()) {
        let status = value["fields"]["status"]["name"].as_str().map_or(String::new(), |status| format!(" ({status})"));
        return Some(format!("{key} {summary}{status}"));
    }
    if let (Some(parent), Some(child)) = (text("value"), value["child"]["value"].as_str()) {
        return Some(format!("{parent} > {child}"));
    }
    ["name", "value", "filename"].iter().find_map(|name| text(name)).map(str::to_owned)
}
