//! The fields of an issue, given by name and value as `read` shows them.

use std::str::FromStr;

use dc_markup::markdown_to_wiki;
use serde_json::{Map, Value, json};

use crate::change::Steps;
use crate::cli::Entries;
use crate::http::{Client, Failure, Request, below};
use crate::jira::{self, one_line, or_dash, plain, text};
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

/// The changes of one field.
struct Change<'a> {
    id: &'a str,
    field: &'a Value,
    set: Option<Vec<Known>>,
    add: Vec<Known>,
    remove: Vec<Known>,
}

/// More names or values than this are only counted.
const MOST_NAMES: usize = 60;
const MOST_USERS: &str = "10";

/// Fields that another command changes.
const ELSEWHERE: [(&str, &str); 5] = [
    ("status", "issue transition"),
    ("description", "issue update"),
    ("comment", "issue comment"),
    ("issuelinks", "issue link"),
    ("attachment", "issue attach"),
];

/// Changes the fields of the issue `key` as `entries` say.
pub fn edit(client: &Client<'_>, key: &str, entries: &Entries) -> Result<Steps, Failure> {
    let issue = client.get(&["rest", "api", "2", "issue", key], &[("expand", "names,editmeta")], "key")?;
    let form = Form { client, place: format!("issue {key}"), issue: &issue, fields: &issue["editmeta"]["fields"] };
    let (body, changes) = form.fill(&entries.set, &entries.add, &entries.remove)?;
    Ok(Steps {
        name: jira::name(&issue),
        url: client.url(&["browse", key]),
        steps: vec![(changes, Request::put(jira::issue_url(client.base, key), Value::Object(body)))],
    })
}

/// Moves the issue `key` to the status `to`, or by the transition of this name, and gives fields a value on the way.
pub fn transition(client: &Client<'_>, key: &str, to: &str, set: &[Entry]) -> Result<Steps, Failure> {
    let issue = client.get(&["rest", "api", "2", "issue", key], &[("expand", "names")], "key")?;
    let path = ["rest", "api", "2", "issue", key, "transitions"];
    let found = client.get(&path, &[("expand", "transitions.fields")], "transitions")?;
    let all = found["transitions"].as_array().map_or(&[][..], Vec::as_slice);
    let named = |name: fn(&Value) -> &Value| {
        let is = |one: &&Value| name(one).as_str().is_some_and(|name| name.to_lowercase() == to.to_lowercase());
        all.iter().filter(is).collect::<Vec<_>>()
    };
    let by_status = named(|one| &one["to"]["name"]);
    let by_name = named(|one| &one["name"]);
    let status = or_dash(&issue["fields"]["status"]);
    let [transition] = (if by_status.len() == 1 || by_name.is_empty() { &by_status } else { &by_name })[..] else {
        return Err(Failure::refused(if by_status.is_empty() {
            let reachable = jira::reachable(&found["transitions"]).unwrap_or_else(|| "no other status".to_owned());
            format!("issue {key} is {status} and cannot go to {to:?} from there; it can go to: {reachable}")
        } else {
            let names: Vec<_> = by_status.iter().map(|one| text(&one["name"])).collect();
            format!("several transitions go to {to}; give the name of one with --to: {}", names.join(", "))
        }));
    };
    let place = format!("the transition {}", text(&transition["name"]));
    let form = Form { client, place, issue: &issue, fields: &transition["fields"] };
    let (mut body, changes) = form.fill(set, &[], &[])?;
    form.refuse_missing(&body)?;
    body.insert("transition".to_owned(), json!({"id": transition["id"]}));
    let url = below(client.base, &path);
    let changes = format!("Status: {status} -> {}\n{changes}", or_dash(&transition["to"]));
    Ok(Steps {
        name: jira::name(&issue),
        url: client.url(&["browse", key]),
        steps: vec![(changes, Request::act(url, Value::Object(body), Value::is_null))],
    })
}

/// The fields that a request can change.
pub struct Form<'a> {
    pub client: &'a Client<'a>,
    /// What takes them, such as `issue PROJ-1`.
    pub place: String,
    /// As it is, with the names of its fields.
    pub issue: &'a Value,
    /// By id, in the form of `editmeta`.
    pub fields: &'a Value,
}

impl Form<'_> {
    /// `fields` and `update` of a request, and what changes, a line for each field.
    pub fn fill(
        &self,
        set: &[Entry],
        add: &[Entry],
        remove: &[Entry],
    ) -> Result<(Map<String, Value>, String), Failure> {
        let mut changes: Vec<Change<'_>> = Vec::new();
        let all = set.iter().map(|e| ("--set", e)).chain(add.iter().map(|e| ("--add", e)));
        for (option, entry) in all.chain(remove.iter().map(|e| ("--remove", e))) {
            let (id, field) = self.find(&entry.field)?;
            let at = changes.iter().position(|change| change.id == id).unwrap_or(changes.len());
            if at == changes.len() {
                changes.push(Change { id, field, set: None, add: Vec::new(), remove: Vec::new() });
            }
            let (change, name) = (&mut changes[at], text(&field["name"]));
            if change.set.is_some() {
                let advice = "give all its values in one --set, or only --add and --remove";
                return Err(Failure::refused(format!("{name} is given twice; {advice}")));
            }
            let values = self.values(field, &name, &entry.value)?;
            let can_have_several = field["operations"].as_array().is_some_and(|all| all.contains(&json!("add")));
            if option != "--set" && !can_have_several {
                return Err(Failure::refused(format!("{name} has one value only; use --set")));
            }
            match option {
                "--set" => change.set = Some(values),
                "--add" => change.add.extend(values),
                _ => change.remove.extend(values),
            }
        }
        let mut lines = String::new();
        let (mut fields, mut update) = (Map::new(), Map::new());
        for Change { id, field, set, add, remove } in changes {
            let (name, old) = (text(&field["name"]), &self.issue["fields"][id]);
            let new = match set {
                Some(values) => {
                    let new = shown(&values);
                    let mut values = values.into_iter().map(|(value, _)| value);
                    let value = if is_list(field) { values.collect() } else { values.next().unwrap_or_default() };
                    fields.insert(id.to_owned(), value);
                    new
                }
                None => {
                    let new = self.changed(&name, old, &add, &remove)?;
                    let add = add.into_iter().map(|(value, _)| json!({"add": value}));
                    let remove = remove.into_iter().map(|(value, _)| json!({"remove": value}));
                    update.insert(id.to_owned(), add.chain(remove).collect());
                    new
                }
            };
            lines += &format!("{name}: {} -> {new}\n", or_dash(old));
        }
        let parts = [("fields", fields), ("update", update)].into_iter().filter(|(_, part)| !part.is_empty());
        Ok((parts.map(|(name, part)| (name.to_owned(), Value::Object(part))).collect(), lines))
    }

    /// Refuses `body` if it lacks a field that has to be there.
    fn refuse_missing(&self, body: &Map<String, Value>) -> Result<(), Failure> {
        let given = |id: &str| body.get("fields").is_some_and(|fields| !fields[id].is_null());
        let fields = self.fields.as_object().into_iter().flatten();
        let missing =
            fields.filter(|(id, field)| field["required"] == true && field["hasDefaultValue"] != true && !given(id));
        let missing: Vec<_> = missing
            .map(|(_, field)| {
                let values = jira::values(&field["allowedValues"]).map_or(String::new(), |all| format!(" ({all})"));
                format!("--set \"{}=...\"{values}", text(&field["name"]))
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Failure::refused(format!("{} needs {}", self.place, missing.join(" and "))))
    }

    /// The values of the field `name` with `add` and without `remove`.
    fn changed(&self, name: &str, old: &Value, add: &[Known], remove: &[Known]) -> Result<String, Failure> {
        let mut values: Vec<_> = old.as_array().into_iter().flatten().filter_map(plain).collect();
        for (_, gone) in remove {
            let Some(at) = values.iter().position(|value| value == gone) else {
                let message = format!("{name} of {} does not have {gone:?}; it has: {}", self.place, or_dash(old));
                return Err(Failure::refused(message));
            };
            values.remove(at);
        }
        let new = add.iter().map(|(_, new)| new).filter(|new| !values.contains(new)).cloned().collect::<Vec<_>>();
        values.extend(new);
        Ok(if values.is_empty() { "-".to_owned() } else { values.join(", ") })
    }

    /// The field with this name or id, in capitals or not.
    fn find(&self, wanted: &str) -> Result<(&str, &Value), Failure> {
        let known = self.fields.as_object().into_iter().flatten().map(|(id, field)| (id.as_str(), &field["name"]));
        let others = self.issue["names"].as_object().into_iter().flatten().map(|(id, name)| (id.as_str(), name));
        let mut all: Vec<_> = known.chain(others.filter(|(id, _)| self.fields[id].is_null())).collect();
        let is_same = |known: &str| known.to_lowercase() == wanted.to_lowercase();
        let is_exact = |(id, name): &(&str, &Value)| *id == wanted || **name == wanted;
        if all.iter().any(is_exact) {
            all.retain(is_exact);
        } else {
            all.retain(|(id, name)| is_same(id) || name.as_str().is_some_and(is_same));
        }
        match all[..] {
            [(id, _)] if ELSEWHERE.iter().any(|(other, _)| *other == id) => {
                let command = ELSEWHERE.iter().find(|(other, _)| *other == id).map_or("", |(_, command)| command);
                Err(Failure::refused(format!("{wanted} is changed with {command}")))
            }
            [(id, _)] if !self.fields[id].is_null() => Ok((id, &self.fields[id])),
            [_, _, ..] => {
                let ids = all.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ");
                Err(Failure::refused(format!("several fields have the name {wanted:?}; give the id: {ids}")))
            }
            _ => Err(Failure::refused(format!("{} takes no field {wanted:?}; it takes: {}", self.place, self.names()))),
        }
    }

    fn names(&self) -> String {
        let fields = self.fields.as_object().into_iter().flatten();
        let own = fields.filter(|(id, _)| !ELSEWHERE.iter().any(|(other, _)| other == id));
        let mut names: Vec<_> = own.map(|(_, field)| text(&field["name"])).collect();
        names.sort_unstable();
        listed(&names)
    }

    /// The values in `given`. An empty text has none.
    fn values(&self, field: &Value, name: &str, given: &str) -> Result<Vec<Known>, Failure> {
        let schema = &field["schema"];
        if given.is_empty() {
            return Ok(Vec::new());
        }
        if !is_list(field) {
            let kind = if schema["custom"] == SPRINT { "number" } else { schema["type"].as_str().unwrap_or_default() };
            return Ok(vec![self.value(field, name, kind, given)?]);
        }
        let kind = schema["items"].as_str().unwrap_or_default();
        let parts: Vec<_> = given.split(',').collect();
        let (mut values, mut start) = (Vec::new(), 0);
        while start < parts.len() {
            // The name of a value can have a comma in it.
            let longest = (start + 1..=parts.len()).rev().find_map(|end| {
                let value = known(&field["allowedValues"], parts[start..end].join(",").trim())?;
                Some((end, (json!({"id": value["id"]}), or_dash(value))))
            });
            let (end, value) = match longest {
                Some(found) => found,
                None => (start + 1, self.value(field, name, kind, parts[start].trim())?),
            };
            values.push(value);
            start = end;
        }
        Ok(values)
    }

    fn value(&self, field: &Value, name: &str, kind: &str, given: &str) -> Result<Known, Failure> {
        let schema = &field["schema"];
        let is_wiki = schema["custom"] == jira::TEXT || schema["system"] == "environment";
        let own = |value: Value| Ok((value, one_line(given)));
        match kind {
            "number" => given
                .parse::<serde_json::Number>()
                .map(|number| (Value::Number(number), given.to_owned()))
                .map_err(|_| Failure::refused(format!("{name} takes a number, not {given:?}"))),
            "string" if is_wiki => {
                let body = markdown_to_wiki(given, &|_| None, &|_| None, &theme::MARKUP);
                let body = body.map_err(|e| Failure::refused(format!("cannot convert {name}: {e}")))?;
                Ok((json!(body.text), one_line(&body.text)))
            }
            "string" if is_list(field) && given.contains(char::is_whitespace) => {
                Err(Failure::refused(format!("{name} takes values without a space in them, not {given:?}")))
            }
            "string" | "date" | "datetime" | "any" => own(json!(given)),
            "user" => self.user(given),
            "group" => own(json!({"name": given})),
            "issuelink" => own(json!({"key": given})),
            _ if field["allowedValues"].is_array() => {
                let allowed = &field["allowedValues"];
                if let Some(value) = known(allowed, given) {
                    return Ok((json!({"id": value["id"]}), or_dash(value)));
                }
                // Of an option that has others below it, as `read` shows it.
                let Some((parent, child)) = given.split_once(" > ") else { return Err(unknown(name, allowed, given)) };
                let parent = known(allowed, parent).ok_or_else(|| unknown(name, allowed, parent))?;
                let below = &parent["children"];
                let child = known(below, child).ok_or_else(|| unknown(name, below, child))?;
                let value = json!({"id": parent["id"], "child": {"id": child["id"]}});
                Ok((value, format!("{} > {}", or_dash(parent), or_dash(child))))
            }
            _ => Err(Failure::refused(format!("atldc cannot give a value to {name}, which is a {kind}"))),
        }
    }

    /// The user with this name. `currentUser()` is what JQL calls the one that the token is of.
    fn user(&self, given: &str) -> Result<Known, Failure> {
        let path = |last| ["rest", "api", "2", last];
        let user = if given.eq_ignore_ascii_case("currentUser()") {
            self.client.get(&path("myself"), &[], "name")
        } else {
            self.client.get(&path("user"), &[("username", given)], "name")
        };
        match user {
            Ok(user) => Ok((json!({"name": user["name"]}), or_dash(&user))),
            Err(failure) if failure.status == Some(404) => {
                let query = [("username", given), ("maxResults", MOST_USERS)];
                let found = self.client.any(&["rest", "api", "2", "user", "search"], &query)?;
                let found = plain(&found).map_or(String::new(), |found| format!("; users that match: {found}"));
                Err(Failure::refused(format!("there is no user {given:?}{found}")))
            }
            Err(failure) => Err(failure),
        }
    }
}

fn is_list(field: &Value) -> bool {
    // The API takes one sprint for this field, by its number.
    field["schema"]["type"] == "array" && field["schema"]["custom"] != SPRINT
}

const SPRINT: &str = "com.pyxis.greenhopper.jira:gh-sprint";

/// The one of the `allowed` values that `given` names.
fn known<'a>(allowed: &'a Value, given: &str) -> Option<&'a Value> {
    let all = allowed.as_array()?;
    let find = |is_same: &dyn Fn(&str) -> bool| {
        let mut all = all.iter();
        all.find(|value| ["name", "value", "id"].iter().any(|name| value[name].as_str().is_some_and(is_same)))
    };
    find(&|name| name == given).or_else(|| find(&|name| name.to_lowercase() == given.to_lowercase()))
}

fn unknown(name: &str, allowed: &Value, given: &str) -> Failure {
    let values: Vec<_> = allowed.as_array().into_iter().flatten().filter_map(plain).collect();
    let values = if values.is_empty() { "it has no values".to_owned() } else { format!("it has: {}", listed(&values)) };
    Failure::refused(format!("{name} has no value {given:?}; {values}"))
}

/// The names, or the first of them and how many more there are.
pub fn listed(names: &[String]) -> String {
    let more = names.len().saturating_sub(MOST_NAMES);
    let shown = names[..names.len() - more].join(", ");
    if more == 0 { shown } else { format!("{shown}, and {more} more") }
}

fn shown(values: &[Known]) -> String {
    let all: Vec<_> = values.iter().map(|(_, shown)| shown.as_str()).collect();
    if all.is_empty() { "-".to_owned() } else { all.join(", ") }
}
