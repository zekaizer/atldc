//! The fields of an issue, given by name and value as `read` shows them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::str::FromStr;

use dc_markup::{Lost, markdown_to_wiki};
use serde_json::{Map, Value, json};
use url::Url;

use crate::change::Steps;
use crate::cli::Entries;
use crate::http::{Client, Failure, Request, below};
use crate::jira::{self, OnBoard, one_line, or_dash, plain, text};
use crate::theme;

/// A field, by name or id, and a value for it.
#[derive(Clone)]
pub struct Entry {
    field: String,
    value: String,
}

impl FromStr for Entry {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text.split_once('=') {
            Some((field, value)) if !field.trim().is_empty() => {
                Ok(Self { field: field.trim().to_owned(), value: value.trim().to_owned() })
            }
            _ => Err(format!("give FIELD=VALUE; \"{}=\" empties the field", text.trim_matches(['=', ' ']))),
        }
    }
}

/// What the REST API takes for a value, and the value as one reads it.
type Known = (Value, String);

/// The option that an entry was given with.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Set,
    Add,
    Remove,
}

/// What a field gets.
enum New {
    /// These values in place of the present ones. None empties the field.
    Whole(Vec<Known>),
    /// Some values more, and some less.
    Parts { add: Vec<Known>, remove: Vec<Known> },
}

/// The changes of one field.
struct Change<'a> {
    id: &'a str,
    field: &'a Value,
    new: New,
    /// What the new value lost in the conversion from Markdown.
    lost: Lost,
}

/// More names or values than this are only counted.
const MOST_NAMES: usize = 60;

/// Fields that another command changes.
const ELSEWHERE: [(&str, &str); 5] = [
    ("status", "issue transition"),
    ("description", "issue update"),
    ("comment", "issue comment"),
    ("issuelinks", "issue link"),
    ("attachment", "issue attach"),
];

/// The field with the number of those who get a message about each change.
pub const WATCHERS: &str = "watches";

/// Fields that no screen has. A field of an app can have the name of one and be on the screen.
const OFF_SCREEN: [&str; 3] = ["status", "project", "parent"];

/// Kinds of custom field that Jira Software has. Their names depend on the language of the user.
const SPRINT: &str = "com.pyxis.greenhopper.jira:gh-sprint";
const EPIC: &str = "com.pyxis.greenhopper.jira:gh-epic-link";
/// The name of an epic, which only an epic has.
const EPIC_NAME: &str = "com.pyxis.greenhopper.jira:gh-epic-label";

/// What JQL and the help call some fields in every language, by the id or the kind, and the name that atldc has for the
/// summary.
const OTHER_NAMES: [(&str, &str); 16] = [
    ("type", "issuetype"),
    ("due", "duedate"),
    ("fixVersion", "fixVersions"),
    ("affectedVersion", "versions"),
    ("component", "components"),
    ("level", "security"),
    ("title", "summary"),
    ("Issue Type", "issuetype"),
    ("Due Date", "duedate"),
    ("Fix Version/s", "fixVersions"),
    ("Affects Version/s", "versions"),
    ("Component/s", "components"),
    ("watcher", WATCHERS),
    ("watchers", WATCHERS),
    ("Sprint", SPRINT),
    ("Epic Link", EPIC),
];

/// If `wanted`, in capitals or not, is the id of a field, its name, or what it is called elsewhere. `kind` is that of a
/// custom field.
pub fn is_called(id: &str, name: &Value, kind: &Value, wanted: &str) -> bool {
    is_same(id, wanted) || name.as_str().is_some_and(|name| is_same(name, wanted)) || is_other_name(id, kind, wanted)
}

fn is_other_name(id: &str, kind: &Value, wanted: &str) -> bool {
    let is_number = |number| is_same(&format!("cf[{number}]"), wanted);
    OTHER_NAMES.iter().any(|(known, of)| is_same(known, wanted) && (*of == id || kind == of))
        || id.strip_prefix("customfield_").is_some_and(is_number)
}

fn is_same(known: &str, wanted: &str) -> bool {
    known.trim().to_lowercase() == wanted.trim().to_lowercase()
}

/// If a field with this `schema` is the one for the sprint or for the epic.
fn on_board(schema: &Value) -> Option<OnBoard> {
    match schema["custom"].as_str()? {
        SPRINT => Some(OnBoard::Sprint),
        EPIC => Some(OnBoard::Epic),
        _ => None,
    }
}

/// The boards of a project that can have sprints, and the active and future sprints on them.
struct Sprints {
    boards: Vec<Value>,
    sprints: Vec<Value>,
}

/// What was asked for by now, by the key of the project. A project can have many boards, and each takes a request.
#[derive(Default)]
pub struct Boards(RefCell<BTreeMap<String, Rc<Sprints>>>);

/// What a request says to change fields.
pub struct Filled {
    fields: Map<String, Value>,
    update: Map<String, Value>,
    /// The id of each field, and its change as a line.
    lines: Vec<(String, String)>,
    lost: Lost,
}

impl Filled {
    /// What `of` makes of the body.
    fn request(self, of: impl FnOnce(Map<String, Value>) -> Request) -> Request {
        let parts = [("fields", self.fields), ("update", self.update)].into_iter().filter(|(_, part)| !part.is_empty());
        of(parts.map(|(name, part)| (name.to_owned(), Value::Object(part))).collect()).simplified(&self.lost)
    }

    /// Takes the lines out of the fields for which `is_wanted` holds.
    fn take_lines(&mut self, is_wanted: impl Fn(&str) -> bool) -> String {
        self.lines.extract_if(.., |(id, _)| is_wanted(id)).map(|(_, line)| line).collect()
    }
}

/// Changes the fields of the issue `key` as `entries` say.
pub fn edit(client: &Client<'_>, boards: &Boards, key: &str, entries: &Entries) -> Result<Steps, Failure> {
    let query = [("expand", "names,schema,editmeta")];
    let mut issue = client.get(&["rest", "api", "2", "issue", key], &query, "key")?;
    let mut fields = issue["editmeta"]["fields"].clone();
    let watchers = issue["names"][WATCHERS].clone();
    if !watchers.is_null() {
        let schema = json!({"type": "array", "items": "user"});
        fields[WATCHERS] = json!({"name": watchers, "schema": schema, "operations": ["add", "remove"]});
    }
    if entries.add.iter().chain(&entries.remove).any(|e| is_called(WATCHERS, &watchers, &Value::Null, &e.field)) {
        // An issue has only their number.
        issue["fields"][WATCHERS] = jira::watchers(client, &text(&issue["key"]))?;
    }
    // A board can have issues whose edit screen has no sprint or no epic. The API of the boards takes these for them, the
    // epic only with the right to edit the issue, without which Jira gives no fields.
    let can_edit = issue["editmeta"]["fields"].as_object().is_some_and(|fields| !fields.is_empty());
    let kinds = issue["schema"].as_object().into_iter().flatten();
    let by_board = kinds.filter_map(|(id, schema)| Some((id.as_str(), on_board(schema)?)));
    let by_board = by_board.filter(|(id, kind)| (*kind == OnBoard::Sprint || can_edit) && fields[id].is_null());
    let by_board: Vec<_> = by_board.collect();
    for (id, _) in &by_board {
        fields[id] = json!({"name": issue["names"][id], "schema": issue["schema"][id], "operations": ["set"]});
    }
    let (project, place) = (project_of(&issue), format!("issue {key}"));
    let form = Form { client, boards, project: &project, place, issue: &issue, fields: &fields, options: &[] };
    let mut changes = form.changes(&entries.set, &entries.add, &entries.remove)?;
    let watchers: Vec<_> = changes.extract_if(.., |change| change.id == WATCHERS).collect();
    let watchers = watchers.into_iter().flat_map(|change| form.watch(change));
    let mut filled = form.fill(changes);
    let by_board = by_board.into_iter().filter_map(|(id, kind)| {
        let place = filled.fields.remove(id)?;
        let request = jira::by_board(client.base, &text(&issue["key"]), kind, &place);
        Some((filled.take_lines(|known| known == id), request))
    });
    let by_board: Vec<_> = by_board.collect();
    let lines = filled.take_lines(|_| true);
    let put = (!lines.is_empty()).then(|| {
        let url = jira::issue_url(client.base, key);
        (lines, filled.request(|body| Request::put(url, Value::Object(body))))
    });
    Ok(Steps {
        name: jira::name(&issue),
        url: client.url(&["browse", key]),
        steps: put.into_iter().chain(by_board).chain(watchers).collect(),
    })
}

/// Moves the issue `key` to the status `to`, or by the transition with this name or id, and gives fields a value on the way.
/// If it has the status and no transition leads back to it, there is nothing to do.
pub fn transition(client: &Client<'_>, boards: &Boards, key: &str, to: &str, set: &[Entry]) -> Result<Steps, Failure> {
    let issue = client.get(&["rest", "api", "2", "issue", key], &[("expand", "names")], "key")?;
    let path = ["rest", "api", "2", "issue", key, "transitions"];
    let found = client.get(&path, &[("expand", "transitions.fields")], "transitions")?;
    let all: Vec<_> = found["transitions"].as_array().into_iter().flatten().collect();
    let names = |one: &Value| vec![jira::way(one), text(&one["to"]["name"]), text(&one["name"])];
    let mut fitting = meant(&all, names, to.trim());
    // Of several, the one that `read` lists exactly like this.
    let is_listed_so = |one: &&&Value| jira::way(one).to_lowercase() == to.trim().to_lowercase();
    if let [listed] = fitting.iter().filter(is_listed_so).copied().collect::<Vec<_>>()[..] {
        fitting = vec![listed];
    }
    let status = or_dash(&issue["fields"]["status"]);
    if fitting.is_empty() && is_same(&status, to) {
        if !set.is_empty() {
            let reason = "already and has no transition to it that could change fields; issue edit changes them";
            return Err(Failure::refused(format!("issue {key} is {status} {reason}")));
        }
        let name = format!("{}, which is {status} already", jira::name(&issue));
        return Ok(Steps { name, url: client.url(&["browse", key]), steps: Vec::new() });
    }
    let [transition] = fitting[..] else {
        return Err(Failure::refused(if fitting.is_empty() {
            let reachable = jira::reachable(&found["transitions"]).unwrap_or_else(|| "no other status".to_owned());
            format!("issue {key} is {status} and cannot go to {to:?} from there; it can go to: {reachable}")
        } else {
            let ways: Vec<_> = fitting.iter().map(|one| with_id(&jira::way(one), &one["id"])).collect();
            format!("several transitions fit {to:?}; give one of: {}", ways.join(", "))
        }));
    };
    let (project, place) = (project_of(&issue), format!("the transition {}", text(&transition["name"])));
    let fields = &transition["fields"];
    let form = Form { client, boards, project: &project, place, issue: &issue, fields, options: &[] };
    let mut filled = form.fill(form.changes(set, &[], &[])?);
    form.refuse_missing(&filled.fields)?;
    let changes = filled.take_lines(|_| true);
    let request = filled.request(|mut body| {
        body.insert("transition".to_owned(), json!({"id": transition["id"]}));
        Request::act(below(client.base, &path), Value::Object(body), Value::is_null)
    });
    let changes = format!("Status: {status} -> {}\n{changes}", or_dash(&transition["to"]));
    Ok(Steps { name: jira::name(&issue), url: client.url(&["browse", key]), steps: vec![(changes, request)] })
}

/// Adds the fields in `set` to `body`, which makes a new issue of the type `kind`. Gives a line for each, and what they lost
/// in the conversion from Markdown. Refuses if `body` then lacks a field that has to be there.
pub fn add_to_new(
    client: &Client<'_>,
    project: &str,
    kind: &str,
    set: &[Entry],
    body: &mut Value,
) -> Result<(String, Lost), Failure> {
    let found = jira::new_fields(client, project, kind)?;
    let by_id = found.as_array().into_iter().flatten().map(|field| (text(&field["fieldId"]), field.clone()));
    let mut fields = Value::Object(by_id.collect());
    if !fields["reporter"].is_null() {
        // Jira does not say that it takes the user for the reporter.
        fields["reporter"]["hasDefaultValue"] = json!(true);
    }
    let place = format!("a new {kind} in project {project}");
    let (boards, issue) = (&Boards::default(), &Value::Null);
    let form = Form { client, boards, project, place, issue, fields: &fields, options: &jira::WITH_OPTION };
    let mut filled = form.fill(form.changes(set, &[], &[])?);
    let lines = filled.take_lines(|_| true);
    for (id, value) in filled.fields {
        if !body["fields"][&id].is_null() {
            let name = text(&fields[&id]["name"]);
            return Err(Failure::refused(format!("{name} is given with --set and with --fields-file")));
        }
        body["fields"][&id] = value;
    }
    form.refuse_missing(body["fields"].as_object().unwrap_or(&Map::new()))?;
    Ok((lines, filled.lost))
}

/// The key of the project that has `issue`.
fn project_of(issue: &Value) -> String {
    let key = text(&issue["key"]);
    key.rsplit_once('-').map_or(String::new(), |(project, _)| project.to_owned())
}

/// The fields that a request can change.
pub struct Form<'a> {
    pub client: &'a Client<'a>,
    pub boards: &'a Boards,
    pub project: &'a str,
    /// What takes them, such as `issue PROJ-1`.
    pub place: String,
    /// As it is, with the names of its fields. Null for a new one.
    pub issue: &'a Value,
    /// By id, in the form of `editmeta`.
    pub fields: &'a Value,
    /// The fields that the command has an option for, by id.
    pub options: &'a [(&'a str, &'a str)],
}

impl Form<'_> {
    /// What `set`, `add` and `remove` mean, by field.
    fn changes(&self, set: &[Entry], add: &[Entry], remove: &[Entry]) -> Result<Vec<Change<'_>>, Failure> {
        let mut changes: Vec<Change<'_>> = Vec::new();
        let all = set.iter().map(|e| (Way::Set, e)).chain(add.iter().map(|e| (Way::Add, e)));
        for (way, entry) in all.chain(remove.iter().map(|e| (Way::Remove, e))) {
            let (id, field) = self.find(&entry.field)?;
            let at = changes.iter().position(|change| change.id == id).unwrap_or(changes.len());
            if at == changes.len() {
                let new = New::Parts { add: Vec::new(), remove: Vec::new() };
                changes.push(Change { id, field, new, lost: Lost::default() });
            }
            let (change, name) = (&mut changes[at], text(&field["name"]));
            let New::Parts { add, remove } = &mut change.new else {
                let advice = "give all its values in one --set, or only --add and --remove";
                return Err(Failure::refused(format!("{name} is given twice; {advice}")));
            };
            if way != Way::Set && !takes(field, "add") {
                return Err(Failure::refused(format!("{name} has one value only; use --set")));
            }
            if way == Way::Set && takes(field, "add") && !takes(field, "set") {
                return Err(Failure::refused(format!("{name} takes --add and --remove only")));
            }
            let old = &self.issue["fields"][id];
            let values = match (way, &*entry.value) {
                (Way::Set, "") => Vec::new(),
                (_, "") => return Err(takes_no(field, "empty value")),
                (Way::Remove, given) => self.present(field, old, given)?,
                (_, "-") => return Err(takes_no(field, "\"-\", which stands for an empty field")),
                (_, given) if is_text(field) => {
                    let body = markdown_to_wiki(given, &|_| None, &|_| None, &theme::MARKUP);
                    let body = body.map_err(|e| Failure::refused(format!("cannot convert {name}: {e}")))?;
                    if body.text.trim().is_empty() {
                        return Err(takes_no(field, "text of which the conversion leaves nothing"));
                    }
                    jira::refuse_unknown_users(self.client, &body.users)?;
                    change.lost = body.lost;
                    vec![(json!(body.text), one_line(&body.text))]
                }
                (_, given) => self
                    .values(field, &name, given)
                    .map_err(|failure| if id == "issuetype" { failure.and(&self.other_types()) } else { failure })?,
            };
            match way {
                Way::Set => change.new = New::Whole(values),
                Way::Add => add.extend(values),
                Way::Remove => remove.extend(values),
            }
        }
        for Change { field, new, .. } in &changes {
            let New::Parts { add, remove } = new else { continue };
            if let Some((_, both)) = add.iter().find(|(_, new)| remove.iter().any(|(_, gone)| gone == new)) {
                let name = text(&field["name"]);
                return Err(Failure::refused(format!("{name} is to get {both:?} and to lose it")));
            }
        }
        Ok(changes)
    }

    /// What makes `changes` in one request.
    fn fill(&self, changes: Vec<Change<'_>>) -> Filled {
        let (mut fields, mut update, mut lines, mut all_lost) = (Map::new(), Map::new(), Vec::new(), Lost::default());
        for Change { id, field, new, lost } in changes {
            let (name, old) = (text(&field["name"]), &self.issue["fields"][id]);
            let new = match new {
                New::Whole(values) => {
                    let mut new = kept(field, old);
                    let more: Vec<_> = values.iter().map(|(_, new)| new).filter(|one| !new.contains(one)).collect();
                    new.extend(more.into_iter().cloned());
                    let new = shown(&new);
                    let mut values = values.into_iter().map(|(value, _)| value);
                    let value = if is_list(field) { values.collect() } else { values.next().unwrap_or_default() };
                    fields.insert(id.to_owned(), value);
                    new
                }
                New::Parts { add, remove } => {
                    let new = changed(old, &add, &remove);
                    let add = add.into_iter().map(|(value, _)| json!({"add": value}));
                    let remove = remove.into_iter().map(|(value, _)| json!({"remove": value}));
                    update.insert(id.to_owned(), add.chain(remove).collect());
                    new
                }
            };
            let old = if self.issue.is_null() { String::new() } else { format!("{} -> ", or_dash(old)) };
            let note = if lost.is_empty() { String::new() } else { format!("; simplified: {lost}") };
            lines.push((id.to_owned(), format!("{name}: {old}{new}{}\n", one_line(&note))));
            all_lost.extend(lost);
        }
        Filled { fields, update, lines, lost: all_lost }
    }

    /// Refuses if a field that has to be there has no value, neither in `given` by its id nor in the issue.
    fn refuse_missing(&self, given: &Map<String, Value>) -> Result<(), Failure> {
        let has = |id: &str| plain(given.get(id).unwrap_or(&self.issue["fields"][id])).is_some();
        let fields = self.fields.as_object().into_iter().flatten();
        let missing =
            fields.filter(|(id, field)| field["required"] == true && field["hasDefaultValue"] != true && !has(id));
        let missing: Vec<_> = missing
            .map(|(id, field)| {
                if let Some((_, option)) = self.options.iter().find(|(known, _)| known == id) {
                    return (*option).to_owned();
                }
                let values = jira::values(&field["allowedValues"]).map_or(String::new(), |all| format!(" ({all})"));
                format!("--set \"{}=...\"{values}", text(&field["name"]))
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Failure::refused(format!("{} needs {}", self.place, missing.join(" and "))))
    }

    /// The field that `wanted` means: by its id, its name in capitals or not, or what it is called elsewhere, in this
    /// order. Of several with one name, one that is on the screen is meant, and of these that of Jira itself.
    fn find(&self, wanted: &str) -> Result<(&str, &Value), Failure> {
        let known = self.fields.as_object().into_iter().flatten().map(|(id, field)| (id.as_str(), &field["name"]));
        let others = self.issue["names"].as_object().into_iter().flatten().map(|(id, name)| (id.as_str(), name));
        let mut all: Vec<_> = known.chain(others.filter(|(id, _)| self.fields[id].is_null())).collect();
        let distance = |(id, name): &(&str, &Value)| {
            let (name, field) = (text(name), &self.fields[id]);
            let is_there = !field.is_null();
            let is_near = is_there || OFF_SCREEN.contains(id);
            let kind = if is_there { &field["schema"]["custom"] } else { &self.issue["schema"][id]["custom"] };
            match (is_same(id, wanted), is_same(&name, wanted)) {
                _ if *id == wanted || with_id(&name, &json!(id)) == wanted => 0,
                (true, _) if is_there => 1,
                (is_id, is_name) if is_near && (is_id || is_name && name == wanted) => 2,
                (_, true) if is_near => 3,
                (true, _) | (_, true) => 4,
                _ if is_other_name(id, kind, wanted) => 5 + u8::from(!is_near),
                _ => u8::MAX,
            }
        };
        let nearest = all.iter().map(distance).min().filter(|nearest| *nearest < u8::MAX);
        all.retain(|field| Some(distance(field)) == nearest);
        if !self.issue.is_null() {
            // Only a sub-task has the field `parent`.
            self.refuse_fixed(all.first().map_or(&wanted.to_lowercase(), |(id, _)| id))?;
        }
        match all[..] {
            [(id, _)] if self.options.iter().any(|(known, _)| *known == id) => {
                let option = self.options.iter().find(|(known, _)| *known == id).map_or("", |(_, option)| option);
                Err(Failure::refused(format!("{wanted} is given with {option}")))
            }
            [(id, _)] if ELSEWHERE.iter().any(|(other, _)| *other == id) => {
                let command = ELSEWHERE.iter().find(|(other, _)| *other == id).map_or("", |(_, command)| command);
                Err(Failure::refused(format!("{wanted} is changed with {command}")))
            }
            [(id, _)] if !self.fields[id].is_null() => Ok((id, &self.fields[id])),
            [_, _, ..] => {
                let ids = all.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ");
                Err(Failure::refused(format!("several fields have the name {wanted:?}; give the id: {ids}")))
            }
            _ => Err(self.takes_no_field(wanted)),
        }
    }

    fn takes_no_field(&self, wanted: &str) -> Failure {
        let (place, names) = (&self.place, self.names());
        let is_empty = |fields: &Value| fields.as_object().is_some_and(Map::is_empty);
        Failure::refused(if is_empty(&self.issue["editmeta"]["fields"]) {
            let reason = "that depends on the rights of the user and on the status of the issue";
            let only = if names.is_empty() { names } else { format!("; it takes only: {names}") };
            format!("{place} takes no field {wanted:?}, as this token cannot edit it: {reason}{only}")
        } else if is_empty(self.fields) {
            format!("{place} takes no fields")
        } else {
            format!("{place} takes no field {wanted:?}; it takes: {names}")
        })
    }

    /// Refuses a field that Jira does not change by REST. A new project or parent is answered with a 204 and changes
    /// nothing. A sub-task has its project, sprint and epic from its parent.
    fn refuse_fixed(&self, id: &str) -> Result<(), Failure> {
        let [key, parent] = [&self.issue["key"], &self.issue["fields"]["parent"]["key"]].map(text);
        let field = &self.fields[id];
        let is_of_parent = id == "project" || on_board(&field["schema"]).is_some();
        Err(Failure::refused(match (id, parent.is_empty()) {
            (_, false) if is_of_parent => {
                let name = text(&self.issue["names"][id]);
                format!("{key} is a sub-task and has the {name} of its parent {parent}")
            }
            ("project", _) => {
                let url = self.in_browser("MoveIssue!default.jspa");
                let advice = "atldc can make a new issue there with issue create, and connect the two with issue link";
                format!("Jira moves an issue to another project only in a browser, at {url}; {advice}")
            }
            ("parent", true) => {
                format!("Jira makes an issue a sub-task only in a browser, at {}", self.in_browser("ConvertIssue.jspa"))
            }
            ("parent", false) => {
                let url = self.in_browser("MoveSubTaskChooseOperation!default.jspa");
                format!("Jira gives a sub-task another parent only in a browser, at {url}")
            }
            ("issuetype", false) => {
                let [sub, other] = ["MoveSubTaskChooseOperation!default.jspa", "ConvertSubTask.jspa"]
                    .map(|page| self.in_browser(page));
                let ways = format!("to another type of sub-task at {sub}, or to a type of other issues at {other}");
                format!("{key} is a sub-task, and atldc does not change its type; a browser can, {ways}")
            }
            _ => return Ok(()),
        }))
    }

    /// Of the types that Jira does not offer for an issue that is no sub-task.
    fn other_types(&self) -> String {
        let [sub, moved] = ["ConvertIssue.jspa", "MoveIssue!default.jspa"].map(|page| self.in_browser(page));
        format!("only a browser makes it a sub-task, at {sub}, or gives it a type with another workflow, at {moved}")
    }

    /// The page of Jira that changes the issue.
    fn in_browser(&self, page: &str) -> Url {
        let mut url = self.client.url(&["secure", page]);
        url.query_pairs_mut().append_pair("id", &text(&self.issue["id"]));
        url
    }

    fn names(&self) -> String {
        let fields = self.fields.as_object().into_iter().flatten();
        let own = fields.filter(|(id, _)| !ELSEWHERE.iter().chain(self.options).any(|(other, _)| other == id));
        let mut names = distinct(&own.map(|(id, field)| (text(&field["name"]), json!(id))).collect::<Vec<_>>());
        names.sort_unstable();
        listed(&names, ", ")
    }

    /// The values in `given`, which is not empty.
    fn values(&self, field: &Value, name: &str, given: &str) -> Result<Vec<Known>, Failure> {
        let schema = &field["schema"];
        if !is_list(field) {
            return Ok(vec![match on_board(schema) {
                Some(OnBoard::Sprint) => self.sprint(name, given)?,
                Some(OnBoard::Epic) => self.epic(name, given)?,
                None => self.value(field, name, schema["type"].as_str().unwrap_or_default(), given)?,
            }]);
        }
        let kind = schema["items"].as_str().unwrap_or_default();
        let mut all = field["allowedValues"].clone();
        if kind == "user" && given.contains(',') {
            let mut users = self.in_brackets(given)?;
            users.retain(|user| or_dash(user).contains(','));
            all = Value::Array(users);
        }
        each_value(field, &all, given, |part| self.value(field, name, kind, part))
    }

    /// The values in `given`, all of which are in `old`, the present value of `field`. The field can have some that it does
    /// not allow any more.
    fn present(&self, field: &Value, old: &Value, given: &str) -> Result<Vec<Known>, Failure> {
        let is_user = field["schema"]["items"] == "user";
        let values = each_value(field, old, given, |part| {
            let wanted = if is_user { self.user(part)? } else { (Value::Null, one_line(part)) };
            if values_of(old).contains(&wanted.1) {
                return Ok(wanted);
            }
            let (name, all) = (text(&field["name"]), or_dash(old));
            Err(Failure::refused(format!("{name} of {} does not have {:?}; it has: {all}", self.place, wanted.1)))
        })?;
        let kept = kept(field, old);
        if let Some((_, version)) = values.iter().find(|(_, one)| kept.contains(one)) {
            let (name, reason) = (text(&field["name"]), "as Jira removes no archived version from an issue");
            return Err(Failure::refused(format!("{name} of {} keeps {version:?}, {reason}", self.place)));
        }
        Ok(values)
    }

    fn value(&self, field: &Value, name: &str, kind: &str, given: &str) -> Result<Known, Failure> {
        let own = |value: Value| Ok((value, one_line(given)));
        match kind {
            "number" => given
                .parse::<serde_json::Number>()
                .map(|number| (Value::Number(number), given.to_owned()))
                .map_err(|_| Failure::refused(format!("{name} takes a number, not {given:?}"))),
            "string" if is_list(field) && given.contains(char::is_whitespace) => {
                Err(Failure::refused(format!("{name} takes values without a space in them, not {given:?}")))
            }
            "string" | "date" | "datetime" | "any" => own(json!(given)),
            "user" => self.user(given),
            "group" => own(json!({"name": given})),
            "issuelink" => own(json!({"key": given})),
            _ if field["allowedValues"].is_array() => {
                let allowed = &field["allowedValues"];
                if let Some(value) = known(name, allowed, given)? {
                    return Ok(for_api(value));
                }
                // Of an option that has others below it, as `read` shows it.
                let Some((parent, child)) = given.split_once(" > ") else { return Err(unknown(name, allowed, given)) };
                let parent = known(name, allowed, parent)?.ok_or_else(|| unknown(name, allowed, parent))?;
                let below = &parent["children"];
                let child = known(name, below, child)?.ok_or_else(|| unknown(name, below, child))?;
                let value = json!({"id": parent["id"], "child": {"id": child["id"]}});
                Ok((value, format!("{} > {}", or_dash(parent), or_dash(child))))
            }
            _ => {
                let is_new = self.issue.is_null();
                let other = if is_new { "; --fields-file takes the form of the REST API for it" } else { "" };
                Err(Failure::refused(format!("atldc cannot give a value to {name}, which is a {kind}{other}")))
            }
        }
    }

    /// The requests for a change of the watchers, one for each.
    fn watch(&self, Change { id, field, new, .. }: Change<'_>) -> Vec<(String, Request)> {
        // `changes` refuses `--set` for them, as `edit` gives them no such operation.
        let New::Parts { add, remove } = new else { return Vec::new() };
        let (name, mut now) = (text(&field["name"]), values_of(&self.issue["fields"][id]));
        let mut steps = Vec::new();
        for (is_new, (user, shown_user)) in
            add.into_iter().map(|user| (true, user)).chain(remove.into_iter().map(|user| (false, user)))
        {
            if now.contains(&shown_user) == is_new {
                continue;
            }
            let before = shown(&now);
            let mut url = below(&jira::issue_url(self.client.base, &text(&self.issue["key"])), &["watchers"]);
            let request = if is_new {
                now.push(shown_user);
                Request::act(url, user["name"].clone(), Value::is_null)
            } else {
                now.retain(|known| *known != shown_user);
                url.query_pairs_mut().append_pair("username", &text(&user["name"]));
                Request::delete(url)
            };
            steps.push((format!("{name}: {before} -> {}\n", shown(&now)), request));
        }
        steps
    }

    /// The active or future sprint with this name on a board of the project, or any that is not closed by its id.
    fn sprint(&self, name: &str, given: &str) -> Result<Known, Failure> {
        let project = self.project;
        let Sprints { boards, sprints } = &*self.sprints(project)?;
        let listed_id = given.strip_suffix(')').and_then(|given| given.rsplit_once(" (id "));
        let id = listed_id.map_or(given, |(_, id)| id);
        let is_id = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        let other = if is_id && sprints.iter().all(|sprint| or_dash(&sprint["id"]) != id) {
            match self.client.get(&["rest", "agile", "1.0", "sprint", id], &[], "id") {
                Err(failure) if failure.status == Some(404) => None,
                sprint => Some(sprint?),
            }
        } else {
            None
        };
        let all: Vec<_> = sprints.iter().chain(&other).collect();
        let list = |sprints: &[&Value]| {
            let all = sprints.iter().map(|sprint| {
                let board = boards.iter().find(|board| board["id"] == sprint["originBoardId"]);
                let board = board.map_or(String::new(), |board| format!(", board {}", text(&board["name"])));
                format!("{}{board}", with_id(&sprint_name(sprint), &sprint["id"]))
            });
            listed(&all.collect::<Vec<_>>(), "; ")
        };
        let others = "A sprint of any other board is given by its id";
        Err(Failure::refused(match meant(&all, |sprint| vec![text(&sprint["name"]), sprint_name(sprint)], given)[..] {
            [sprint] if sprint["state"] == "closed" => {
                let sprint = with_id(&sprint_name(sprint), &sprint["id"]);
                format!("{name} cannot be {sprint}, as a closed sprint takes no issue")
            }
            [sprint] => return Ok((sprint["id"].clone(), sprint_name(sprint))),
            [] if is_id => format!("there is no sprint with the id {id} that you can see"),
            [] if sprints.is_empty() => {
                let none = format!("no board of project {project} has an active or future sprint");
                format!("{name} has no value {given:?}; {none}. {others}")
            }
            [] => {
                let all = list(&all);
                format!("{name} has no value {given:?}; the boards of project {project} have: {all}. {others}")
            }
            ref several => several_values(name, given, &list(several)),
        }))
    }

    fn sprints(&self, project: &str) -> Result<Rc<Sprints>, Failure> {
        if let Some(known) = self.boards.0.borrow().get(project) {
            return Ok(Rc::clone(known));
        }
        let api = ["rest", "agile", "1.0", "board"];
        let boards = self.client.all(&api, &[("projectKeyOrId", project), ("type", "scrum")], "values")?;
        let mut sprints: Vec<Value> = Vec::new();
        for board in &boards {
            let id = board["id"].to_string();
            let path = [&api[..], &[&id, "sprint"]].concat();
            for sprint in self.client.all(&path, &[("state", "active,future")], "values")? {
                // Two boards can show the same one.
                if sprints.iter().all(|known| known["id"] != sprint["id"]) {
                    sprints.push(sprint);
                }
            }
        }
        let found = Rc::new(Sprints { boards, sprints });
        self.boards.0.borrow_mut().insert(project.to_owned(), Rc::clone(&found));
        Ok(found)
    }

    fn epic(&self, name: &str, given: &str) -> Result<Known, Failure> {
        let mut kinds = self.issue["schema"].as_object().into_iter().flatten();
        if kinds.any(|(id, kind)| kind["custom"] == EPIC_NAME && !self.issue["fields"][id].is_null()) {
            let key = text(&self.issue["key"]);
            return Err(Failure::refused(format!("{name}: {key} is an epic, which cannot be in another one")));
        }
        if !jira::is_key(given) {
            return Err(Failure::refused(format!("{name} takes the key of an epic, such as PROJ-123, not {given:?}")));
        }
        let epic = self.client.get(&["rest", "agile", "1.0", "epic", given], &[], "key");
        let epic = epic.map_err(|failure| match failure.status {
            Some(404) => Failure::refused(format!("{name}: {given} is no epic that you can see")),
            _ => failure,
        })?;
        Ok((epic["key"].clone(), text(&epic["key"])))
    }

    /// The user with this name, also as `NAME (username)`. `currentUser()` is what JQL calls the one that the token is of.
    fn user(&self, given: &str) -> Result<Known, Failure> {
        if given.eq_ignore_ascii_case("currentUser()") {
            return Ok(for_api(&self.client.get(&["rest", "api", "2", "myself"], &[], "name")?));
        }
        match jira::user(self.client, given) {
            Err(failure) if failure.code == Failure::REFUSED => {
                let users = self.in_brackets(given)?;
                if let Some(user) = users.iter().find(|user| is_same(&or_dash(user), given)) {
                    return Ok(for_api(user));
                }
                Err(match plain(&Value::Array(users)) {
                    Some(users) => failure.and(&format!("the name in brackets is that of {users}")),
                    None => failure,
                })
            }
            user => Ok(for_api(&user?)),
        }
    }

    /// The users that the server has of those in `given` whose user name is in brackets, as in the form `NAME (username)`.
    fn in_brackets(&self, given: &str) -> Result<Vec<Value>, Failure> {
        let names = given.split(')').filter_map(|part| part.rsplit_once(" (")).map(|(_, name)| name);
        let users = names.collect::<BTreeSet<_>>().into_iter().map(|name| match jira::user(self.client, name) {
            Err(failure) if failure.code == Failure::REFUSED => Ok(None),
            user => user.map(Some),
        });
        users.filter_map(Result::transpose).collect()
    }
}

/// If Jira has this operation for the field.
fn takes(field: &Value, operation: &str) -> bool {
    field["operations"].as_array().is_some_and(|all| all.iter().any(|known| known == operation))
}

fn takes_no(field: &Value, what: &str) -> Failure {
    let name = text(&field["name"]);
    let advice = if takes(field, "set") { format!("; --set \"{name}=\" empties it") } else { String::new() };
    Failure::refused(format!("{name} takes no {what}{advice}"))
}

/// If the field has a text of several lines, which Jira shows as wiki markup.
fn is_text(field: &Value) -> bool {
    field["schema"]["custom"] == jira::TEXT || field["schema"]["system"] == "environment"
}

fn is_list(field: &Value) -> bool {
    // The API takes one sprint for this field, by its number.
    field["schema"]["type"] == "array" && on_board(&field["schema"]) != Some(OnBoard::Sprint)
}

/// The sprint as `read` shows it.
fn sprint_name(sprint: &Value) -> String {
    format!("{} ({})", text(&sprint["name"]).trim(), text(&sprint["state"]).to_uppercase())
}

/// What stays in `old`, the present value of `field`, whatever the new value is: closed sprints and archived versions.
/// Jira 9.12 answers a request to remove one of these with success.
fn kept(field: &Value, old: &Value) -> Vec<String> {
    let is_sprint = on_board(&field["schema"]) == Some(OnBoard::Sprint);
    let is_kept = |one: &Value, shown: &str| one["archived"] == true || is_sprint && shown.ends_with(" (CLOSED)");
    let all = old.as_array().into_iter().flatten().filter_map(|one| Some((one, plain(one)?)));
    all.filter(|(one, shown)| is_kept(one, shown)).map(|(_, shown)| shown).collect()
}

/// Those of `all` that `given` can mean: by one of their `names`, as written or else in other capitals, and by the id.
/// `NAME (id N)`, as a refusal lists them, means one only.
fn meant<'a>(all: &[&'a Value], names: impl Fn(&Value) -> Vec<String>, given: &str) -> Vec<&'a Value> {
    let named = |is_same: &dyn Fn(&str) -> bool| {
        let is = |one: &&Value| {
            let names = names(one);
            names.iter().map(|name| name.trim()).any(|name| is_same(name) || is_same(&with_id(name, &one["id"])))
        };
        all.iter().copied().filter(is).collect::<Vec<_>>()
    };
    let mut found = named(&|name| name == given);
    if found.is_empty() {
        found = named(&|name| name.to_lowercase() == given.to_lowercase());
    }
    let others = all.iter().filter(|one| plain(&one["id"]).is_some_and(|id| id == given));
    let others: Vec<_> = others.filter(|one| found.iter().all(|known| known["id"] != one["id"])).collect();
    found.extend(others);
    found
}

/// The names in `all`, with the ids of those that have the same one.
pub fn distinct(all: &[(String, Value)]) -> Vec<String> {
    let is_only = |name: &String| all.iter().filter(|(other, _)| other == name).count() == 1;
    all.iter().map(|(name, id)| if is_only(name) { name.clone() } else { with_id(name, id) }).collect()
}

fn with_id(name: &str, id: &Value) -> String {
    plain(id).map_or(name.trim().to_owned(), |id| format!("{} (id {id})", name.trim()))
}

/// `list` has those that `given` can mean.
fn several_values(name: &str, given: &str, list: &str) -> String {
    format!("{name} has several values {given:?}; give one of: {list}")
}

/// The one of the `allowed` values that `given` means.
fn known<'a>(name: &str, allowed: &'a Value, given: &str) -> Result<Option<&'a Value>, Failure> {
    let all: Vec<_> = allowed.as_array().into_iter().flatten().collect();
    // A user is given by the user name.
    let names = |value: &Value| [Some(or_dash(value)), value["name"].as_str().map(str::to_owned)];
    match meant(&all, |value| names(value).into_iter().flatten().collect(), given)[..] {
        [] => Ok(None),
        [value] => Ok(Some(value)),
        ref several => {
            let list: Vec<_> = several.iter().map(|value| with_id(&or_dash(value), &value["id"])).collect();
            Err(Failure::refused(several_values(name, given, &listed(&list, ", "))))
        }
    }
}

/// `value`, which is in the form that the REST API gives. Labels are texts, and users and groups have no id.
fn for_api(value: &Value) -> Known {
    let short = match value {
        Value::String(_) => value.clone(),
        _ if value["id"].is_null() => json!({"name": value["name"]}),
        _ => json!({"id": value["id"]}),
    };
    (short, or_dash(value))
}

/// The values in `given`, with a comma between them. The name of one that is in `all` can have a comma in it, and `other`
/// gives those that are not there.
fn each_value(
    field: &Value,
    all: &Value,
    given: &str,
    other: impl Fn(&str) -> Result<Known, Failure>,
) -> Result<Vec<Known>, Failure> {
    let parts: Vec<_> = given.split(',').collect();
    let (mut values, mut start) = (Vec::new(), 0);
    while start < parts.len() {
        let longest = (start + 1..=parts.len()).rev().find_map(|end| {
            let found = known(&text(&field["name"]), all, parts[start..end].join(",").trim());
            found.map(|value| Some((end, for_api(value?)))).transpose()
        });
        let (end, value) = match longest.transpose()? {
            Some(found) => found,
            None if parts[start].trim().is_empty() => return Err(takes_no(field, "empty value")),
            None => (start + 1, other(parts[start].trim())?),
        };
        values.push(value);
        start = end;
    }
    Ok(values)
}

fn values_of(field: &Value) -> Vec<String> {
    field.as_array().into_iter().flatten().filter_map(plain).collect()
}

/// The values in `old` with `add` and without `remove`.
fn changed(old: &Value, add: &[Known], remove: &[Known]) -> String {
    let mut values = values_of(old);
    values.retain(|value| remove.iter().all(|(_, gone)| gone != value));
    let new = add.iter().map(|(_, new)| new).filter(|new| !values.contains(new)).cloned().collect::<Vec<_>>();
    values.extend(new);
    shown(&values)
}

fn unknown(name: &str, allowed: &Value, given: &str) -> Failure {
    let values: Vec<_> = allowed.as_array().into_iter().flatten().filter_map(plain).collect();
    let values =
        if values.is_empty() { "it has no values".to_owned() } else { format!("it has: {}", listed(&values, ", ")) };
    Failure::refused(format!("{name} has no value {given:?}; {values}"))
}

/// The names, or the first of them and how many more there are.
pub fn listed(names: &[String], separator: &str) -> String {
    let more = names.len().saturating_sub(MOST_NAMES);
    let shown = names[..names.len() - more].join(separator);
    if more == 0 { shown } else { format!("{shown}{separator}and {more} more") }
}

fn shown(values: &[String]) -> String {
    if values.is_empty() { "-".to_owned() } else { values.join(", ") }
}
