//! What happened to an issue, as Jira keeps it.

use serde_json::Value;

use crate::http::{Client, Failure};
use crate::jira::{self, field_text, or_dash, plain, text};
use crate::parts::{LONGEST_VALUE, Long, cut};

/// Characters that two long values have in common and that are shown before the first difference.
const BEFORE: usize = 20;

/// The issue `key` with all changes of its fields.
pub fn get(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    let query = [("expand", "changelog"), ("fields", "summary,created,creator")];
    client.get(&["rest", "api", "2", "issue", key], &query, "changelog")
}

/// A line for each changed field.
pub fn show(client: &Client<'_>, issue: &Value) -> Long {
    let (changelog, fields) = (&issue["changelog"], &issue["fields"]);
    let entries = changelog["histories"].as_array().map_or(&[][..], Vec::as_slice);
    let mut head = jira::head(client, issue);
    head += "Changes, the newest first. Texts are in Jira wiki markup, and long ones are cut; --json has all\n";
    let (given, total) = (entries.len(), changelog["total"].as_u64().unwrap_or_default());
    if (given as u64) < total {
        head += &format!("The server gave only {given} of {total} entries\n");
    }
    head += "WHEN | WHO | CHANGE\n";
    let line = |at: &Value, who: &Value, what: &str| format!("{} | {} | {what}\n", text(at), or_dash(who));
    let mut body = String::new();
    // Jira gives the oldest first.
    for entry in entries.iter().rev() {
        let items = entry["items"].as_array().into_iter().flatten();
        // Jira writes this one for a new work log too, with the id as the old value, as if it were gone.
        for item in items.filter(|item| item["field"] != "WorklogId") {
            body += &line(&entry["created"], &entry["author"], &change(item));
        }
    }
    body += &line(&fields["created"], &fields["creator"], "created");
    Long { what: "history", head, body, markdown: false }
}

/// `FIELD: OLD -> NEW`
fn change(item: &Value) -> String {
    let field = text(&item["field"]);
    // The text of a deleted comment is in the place of its id.
    let value = |shown: &str, id: &str| {
        field_text(&field, &item[shown]).or_else(|| plain(&item[id])).unwrap_or_else(|| "-".to_owned())
    };
    let (old, new) = (value("fromString", "from"), value("toString", "to"));
    let is_long = [&old, &new].iter().any(|value| value.chars().count() > LONGEST_VALUE);
    let same = old.chars().zip(new.chars()).take_while(|(old, new)| old == new).count();
    let start = if is_long { same.saturating_sub(BEFORE) } else { 0 };
    format!("{field}: {} -> {}", cut(&old, start), cut(&new, start))
}
