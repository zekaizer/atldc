//! What a value in an answer of Jira reads as.

use serde_json::Value;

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

/// Without a `>` before its lines, a text could go on with a comment of someone else.
pub fn quote(text: &str) -> String {
    let line = |line: &str| if line.is_empty() { ">".to_owned() } else { format!("> {line}") };
    text.replace(LINE_ENDS, " ").split('\n').map(line).collect::<Vec<_>>().join("\n")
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
