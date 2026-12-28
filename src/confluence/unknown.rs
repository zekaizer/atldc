//! What a body needs and the server may not have: macros, their parameters and users.

use std::collections::{BTreeMap, BTreeSet};

use dc_markup::{Body, Macros, NewMacro, USER_KEY, callout_of, is_user};
use serde_json::{Value, json};

use super::{text, user};
use crate::http::{Client, Failure};
use crate::jira::{MOST_USERS, cannot_mention, no_mention};
use crate::servers::Selected;

/// Refuses if the server lacks something that `body` is to have. It would take the body all the same.
pub fn refuse_unknown(client: &Client<'_>, server: &Selected<'_>, body: &Body) -> Result<(), Failure> {
    refuse_unknown_blocks(client, server, &body.macros)?;
    refuse_unknown_macros(client, server.confluence_macros, &body.new_macros)?;
    refuse_unknown_users(client, &body.users)
}

/// Whether the server has this macro. In place of one that it does not have, a page shows a placeholder.
fn has_macro(client: &Client<'_>, name: &str) -> Result<bool, Failure> {
    let escaped = name.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let empty = format!("<ac:structured-macro ac:name=\"{escaped}\" />");
    let question = json!({"value": empty, "representation": "storage"});
    let path = ["rest", "api", "contentbody", "convert", "view"];
    let shown = client.question(&path, &question, "value").map_err(|failure| failure.and("nothing was sent"))?;
    // Any other answer comes from the macro, also an error, such as that it needs a body.
    Ok(shown["value"].as_str().is_none_or(|html| !html.contains("wysiwyg-unknown-macro")))
}

/// For the macros of code blocks. The next edit of the page in a browser loses the code of one that is not there.
fn refuse_unknown_blocks(client: &Client<'_>, server: &Selected<'_>, used: &BTreeSet<String>) -> Result<(), Failure> {
    for (language, name) in server.confluence_macros.iter().filter(|(_, name)| used.contains(*name)) {
        if !has_macro(client, name)? {
            let config = server.config.display();
            return Err(Failure::refused(format!(
                "server {} has no macro {name}, which confluence_macros in {config} names for {language} blocks; \
                 nothing was sent",
                server.name
            )));
        }
    }
    Ok(())
}

/// Parameters that the Jira macro of Confluence writes itself, but that its description does not name.
const OF_JIRA: [&str; 4] = ["columns", "columnIds", "maximumIssues", "count"];

/// For the macros of the notation, by what the macro browser of the editor says of each. Atlassian does not document that
/// for Confluence Data Center. It has nothing for the second name of a macro, so that one only has to be there.
fn refuse_unknown_macros(client: &Client<'_>, blocks: &Macros, used: &[NewMacro]) -> Result<(), Failure> {
    let mut forms: BTreeMap<&str, Value> = BTreeMap::new();
    let mut problems: Vec<String> = Vec::new();
    for new in used {
        let name = &*new.shown.name;
        if !forms.contains_key(name) {
            let path = ["plugins", "macrobrowser", "browse-macros-details.action"];
            let mut found = match client.any(&path, &[("id", name)]) {
                Err(failure) if failure.status == Some(404) => Value::Null,
                found => found.map_err(|failure| failure.and("nothing was sent"))?,
            };
            forms.insert(name, found["details"]["formDetails"].take());
        }
        let form = &forms[name];
        let found = if !form.is_null() {
            macro_problems(new, form, blocks)
        } else if new.before.is_none() && !has_macro(client, name)? {
            vec![format!("server {} has no macro {name}", client.server)]
        } else {
            Vec::new()
        };
        for problem in found {
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(Failure::refused(format!("{}; \\[macro \u{2026}] stays text; nothing was sent", problems.join("; "))))
}

/// What `form`, the description of a macro, says against the use of it. It calls parameters required that no page needs.
fn macro_problems(new: &NewMacro, form: &Value, blocks: &Macros) -> Vec<String> {
    let NewMacro { shown, before } = new;
    let name = &*shown.name;
    if before.is_none() && matches!(form["body"]["bodyType"].as_str(), Some("RICH_TEXT" | "PLAIN_TEXT")) {
        let block = blocks.iter().find(|(_, known)| *known == name);
        let way = match (callout_of(name), block) {
            (Some(callout), _) => format!(" (> [!{callout}] makes it)"),
            (_, Some((language, _))) => format!(" (a {language} code block makes it)"),
            _ if name == "code" => " (a code block makes it)".to_owned(),
            _ => String::new(),
        };
        return vec![format!("the macro {name} needs a body{way}")];
    }
    let known = form["parameters"].as_array().map(Vec::as_slice).unwrap_or_default();
    let more: &[&str] = if name == "jira" { &OF_JIRA } else { &[] };
    let problem = |(key, value): &(String, String)| {
        let is_other_name =
            |known: &Value| known["aliases"].as_array().is_some_and(|all| all.iter().any(|it| it == key));
        let Some(parameter) = known.iter().find(|known| known["name"] == **key || is_other_name(known)) else {
            if more.contains(&&**key) || before.iter().flatten().any(|known| known == key) {
                return None;
            }
            let names = known.iter().map(|known| text(&known["name"])).chain(more.iter().map(|&name| name.to_owned()));
            let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
            let has = if !names.is_empty() {
                names.join(", ")
            } else if known.is_empty() {
                "none".to_owned()
            } else {
                "one without a name".to_owned()
            };
            return Some(format!("the macro {name} has no parameter {key} (it has {has})"));
        };
        let kind = match parameter["type"]["name"].as_str().unwrap_or_default() {
            "confluence-content" => Some("a page"),
            "spacekey" => Some("a space"),
            "username" => Some("a user"),
            "attachment" | "full_attachment" => Some("an attachment"),
            "url" => Some("an address"),
            _ => None,
        };
        // The server stores an element for these, and fails with a text in its place.
        if let Some(kind) = kind {
            let what = format!("the parameter {key} of the macro {name} is {kind}");
            return Some(format!("{what}, which [macro \u{2026}] cannot name"));
        }
        let values = parameter["enumValues"].as_array()?;
        let mut parts = if parameter["multiple"] == true { value.split(',').collect() } else { vec![&**value] };
        parts.retain(|part| !values.iter().any(|value| value == part.trim()));
        let known = || values.iter().map(text).collect::<Vec<_>>().join(", ");
        (!parts.is_empty()).then(|| format!("the macro {name} does not take {key}={value} (it takes {})", known()))
    };
    shown.parameters.iter().filter_map(problem).collect()
}

/// Refuses if the server lacks one of the users that a body is to mention: it would take the body and tell nobody. `read`
/// gives a key where the server does not give the name, so for a key only the answer that nobody has it is a reason.
fn refuse_unknown_users<'a>(client: &Client<'_>, users: impl IntoIterator<Item = &'a String>) -> Result<(), Failure> {
    for name in users {
        if let Some(key) = name.strip_prefix(USER_KEY).filter(|_| is_user(name)) {
            let found = client.get(&["rest", "api", "user"], &[("key", key)], "username");
            if found.is_err_and(|failure| failure.status == Some(404)) {
                let (server, no_mention) = (client.server, no_mention(name));
                return Err(Failure::refused(format!(
                    "server {server} has no user with the key {key:?}; {no_mention}; nothing was sent"
                )));
            }
            continue;
        }
        let found = client.get(&["rest", "api", "user"], &[("username", name)], "username").map_err(|failure| {
            if failure.status != Some(404) {
                return failure.and("nothing was sent");
            }
            // These could end the text in the query, and the search does not look at signs.
            let words = name.replace(['"', '\\'], " ");
            let query = [("cql", &*format!("user.fullname ~ \"{words}\"")), ("limit", MOST_USERS)];
            // The refusal holds without those that match, so it does not depend on the search. Atlassian does not
            // document that one for Confluence Data Center.
            let found = client.get(&["rest", "api", "search"], &query, "results").unwrap_or_default();
            let found = found["results"].as_array().into_iter().flatten().map(|found| user(&found["user"]));
            let found = found.collect::<Vec<_>>().join(", ");
            let found = if found.is_empty() { found } else { format!("; users that match: {found}") };
            let (server, no_mention) = (client.server, no_mention(name));
            Failure::refused(format!("server {server} has no user {name:?}{found}; {no_mention}; nothing was sent"))
        })?;
        if !is_user(name) {
            let (problem, key) = (cannot_mention(name), text(&found["userKey"]));
            return Err(Failure::refused(format!("{problem}; [~{USER_KEY}{key}] does; nothing was sent")));
        }
    }
    Ok(())
}
