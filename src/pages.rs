//! What a page has besides its body: its title, its place and its labels.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use url::Url;

use crate::change::Steps;
use crate::cli::Labels;
use crate::confluence::{self, Page, text};
use crate::http::{Client, Failure, Request, below};
use crate::jira::one_line;

fn steps(client: &Client<'_>, page: &Value, steps: Vec<(String, Request)>) -> Steps {
    Steps { name: confluence::name(page), url: confluence::page_link(client, &text(&page["id"])), steps }
}

pub fn refuse_blank(title: &str) -> Result<(), Failure> {
    if title.trim().is_empty() { Err(Failure::refused("the new title is empty".to_owned())) } else { Ok(()) }
}

/// Refuses a blog post, which is above and below no page.
pub fn refuse_outside_tree(page: &Value) -> Result<(), Failure> {
    if page["type"] == "page" {
        return Ok(());
    }
    Err(Failure::refused(format!("{} has no place in the tree of pages", confluence::name(page))))
}

/// Gives the page the title `title`.
pub fn rename(client: &Client<'_>, page: &Page, title: &str) -> Result<Steps, Failure> {
    refuse_blank(title)?;
    let found = confluence::find_page(client, page, "space,version")?;
    // The title of a blog post has to differ only from those of the same day.
    if found["type"] == "page" {
        confluence::refuse_taken(client, &text(&found["space"]["key"]), title, &found["id"])?;
    }
    let mut put = confluence::next_version(client.base, &found);
    put.body["title"] = json!(title);
    let change = format!("Title: {} -> {}\n", text(&found["title"]), one_line(title));
    Ok(steps(client, &found, vec![(change, put)]))
}

/// Moves the page, and with it those below, below `parent`. The server answers a place that cannot be with a 500 that
/// gives no reason.
pub fn move_below(client: &Client<'_>, page: &Page, parent: &Page) -> Result<Steps, Failure> {
    let found = confluence::find_page(client, page, "space,version,ancestors")?;
    let parent = confluence::find_page(client, parent, "space,ancestors")?;
    let (name, parent_name) = (confluence::name(&found), confluence::name(&parent));
    refuse_outside_tree(&found)?;
    refuse_outside_tree(&parent)?;
    if parent["id"] == found["id"] {
        return Err(Failure::refused(format!("{name} cannot be below itself")));
    }
    if parent["ancestors"].as_array().is_some_and(|all| all.iter().any(|above| above["id"] == found["id"])) {
        return Err(Failure::refused(format!("{parent_name} is below {name}, so it cannot be its parent")));
    }
    confluence::refuse_other_space(&parent, &text(&found["space"]["key"]))?;
    let mut put = confluence::next_version(client.base, &found);
    put.body["ancestors"] = json!([{"id": parent["id"]}]);
    let old = confluence::parent(&found).unwrap_or_else(|| "-".to_owned());
    let new = confluence::id_and_title(&parent);
    Ok(steps(client, &found, vec![(format!("Parent: {old} -> {new} (the pages below move along)\n"), put)]))
}

/// Adds the labels to the page `id`.
pub fn add_labels(base: &Url, id: &str, labels: impl IntoIterator<Item = impl AsRef<str>>) -> Request {
    let global = labels.into_iter().map(|label| json!({"prefix": "global", "name": label.as_ref()})).collect();
    Request::act(labels_url(base, id), global, |made| made["results"].is_array())
}

fn labels_url(base: &Url, id: &str) -> Url {
    below(base, &["rest", "api", "content", id, "label"])
}

/// Adds the labels with one request, and removes them with one for each.
pub fn label(client: &Client<'_>, page: &Page, labels: &Labels) -> Result<Steps, Failure> {
    let found = confluence::find_page(client, page, "metadata.labels")?;
    let (add, remove): (BTreeSet<_>, BTreeSet<_>) = (labels.add.iter().collect(), labels.remove.iter().collect());
    let shown = |labels: &[String]| if labels.is_empty() { "-".to_owned() } else { labels.join(", ") };
    let mut now = confluence::labels(&found);
    if let Some(both) = add.intersection(&remove).next() {
        return Err(Failure::refused(format!("the label {both} is given with both --add and --remove")));
    }
    if let Some(missing) = remove.iter().find(|label| !now.contains(label)) {
        let name = confluence::name(&found);
        return Err(Failure::refused(format!("{name} has no label {missing}; it has: {}", shown(&now))));
    }
    let id = text(&found["id"]);
    let mut changes = Vec::new();
    if !add.is_empty() {
        let old = shown(&now);
        let post = add_labels(client.base, &id, &add);
        now.extend(add.into_iter().filter(|label| !now.contains(label)).cloned().collect::<Vec<_>>());
        changes.push((format!("Labels: {old} -> {}\n", shown(&now)), post));
    }
    for label in remove {
        let old = shown(&now);
        now.retain(|known| known != label);
        let mut url = labels_url(client.base, &id);
        url.query_pairs_mut().append_pair("name", label);
        changes.push((format!("Labels: {old} -> {}\n", shown(&now)), Request::delete(url)));
    }
    Ok(steps(client, &found, changes))
}
