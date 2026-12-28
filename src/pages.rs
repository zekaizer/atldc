//! What a page has besides its body: its title, its place and its labels.

use serde_json::{Value, json};

use crate::change::Steps;
use crate::confluence::{self, Page, text};
use crate::http::{Client, Failure, Request};
use crate::jira::one_line;

fn steps(client: &Client<'_>, page: &Value, steps: Vec<(String, Request)>) -> Steps {
    Steps { name: confluence::name(page), url: confluence::page_link(client, &text(&page["id"])), steps }
}

/// Gives the page the title `title`.
pub fn rename(client: &Client<'_>, page: &Page, title: &str) -> Result<Steps, Failure> {
    if title.trim().is_empty() {
        return Err(Failure::refused("the new title is empty".to_owned()));
    }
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
    if let Some(post) = [&found, &parent].into_iter().find(|page| page["type"] != "page") {
        return Err(Failure::refused(format!("{} has no place in the tree of pages", confluence::name(post))));
    }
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
