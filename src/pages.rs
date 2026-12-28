//! What a page has besides its body: its title, its place and its labels.

use serde_json::json;

use crate::change::Steps;
use crate::confluence::{self, Page, text};
use crate::http::{Client, Failure};
use crate::jira::one_line;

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
    Ok(Steps {
        name: confluence::name(&found),
        url: confluence::page_link(client, &text(&found["id"])),
        steps: vec![(format!("Title: {} -> {}\n", text(&found["title"]), one_line(title)), put)],
    })
}
