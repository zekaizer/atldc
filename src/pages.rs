//! The changes of a page that take no text: its title, its place, its labels, and an old body that comes back.

use std::collections::BTreeSet;

use dc_markup::attached_names;
use serde_json::{Value, json};
use url::Url;

use crate::change::{Steps, UNCHANGED, unshown, unshown_text};
use crate::cli::Labels;
use crate::confluence::{self, Page, text};
use crate::http::{Client, Failure, Request, below};
use crate::jira::one_line;

fn steps(client: &Client<'_>, page: &Value, steps: Vec<(String, Request)>) -> Steps {
    Steps { name: confluence::name(page), url: confluence::page_link(client, &text(&page["id"])), steps }
}

/// `why` says that the page is already as it is to be. Confluence 9.2 answers such a change with success and makes no
/// version.
fn no_change(client: &Client<'_>, page: &Value, why: &str) -> Steps {
    Steps { name: format!("{}, {why}", confluence::name(page)), ..steps(client, page, Vec::new()) }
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
    if found["title"] == title {
        return Ok(no_change(client, &found, "which has this title already"));
    }
    // The title of a blog post has to differ only from those of the same day.
    if found["type"] == "page" {
        confluence::refuse_taken(client, &text(&found["space"]["key"]), title, &found["id"])?;
    }
    let mut put = confluence::next_version(client.base, &found);
    put.body["title"] = json!(title);
    let change = format!("Title: {} -> {}\n", text(&found["title"]), one_line(title));
    Ok(steps(client, &found, vec![(change, put)]))
}

/// Gives the page the body of its version `number` again, in place of the one with the hash `hash`. It goes back as the
/// server gives it, so that nothing of it is lost.
pub fn restore(
    client: &Client<'_>,
    page: &Page,
    number: u32,
    hash: &str,
    note: Option<&str>,
) -> Result<Steps, Failure> {
    let (found, old) = confluence::old_page(client, page)?;
    old.check(hash)?;
    let present = &found["version"]["number"];
    if *present == number {
        return Ok(no_change(client, &found, &format!("whose present version is {number}")));
    }
    let id = text(&found["id"]);
    let version = confluence::old_version(client, &id, number)?;
    let Some(body) = version["body"]["storage"]["value"].as_str() else {
        let message = format!("the server gives no body for version {number} of {}; {UNCHANGED}", old.name);
        return Err(Failure::new(Failure::OTHER, message));
    };
    let title = (version["title"] != found["title"])
        .then(|| format!("version {number} had the title {}", text(&version["title"])));
    if body == old.body {
        let title = title.map_or(String::new(), |title| format!("; {title}"));
        return Ok(no_change(client, &found, &format!("which has the body of version {number} already{title}")));
    }

    let mut lines =
        format!("Body: version {present} -> version {number}, {}\n", confluence::modified(&version["version"]));
    if let Some(note) = note {
        lines += &format!("Note: {}\n", one_line(note));
    }
    if let Some(title) = title {
        lines += &format!("Title: stays {}; {title}\n", text(&found["title"]));
    }
    let mut names = attached_names(body)
        .map_err(|e| Failure::refused(format!("cannot read version {number} of {}: {e}; {UNCHANGED}", old.name)))?;
    if !names.is_empty() {
        // The server finds one by its name in any case.
        for attachment in confluence::all_attachments(client, &id)? {
            let title = attachment["title"].as_str().unwrap_or_default().to_lowercase();
            names.retain(|name| name.to_lowercase() != title);
        }
    }
    if !names.is_empty() {
        let names: Vec<_> = names.iter().map(|name| one_line(name)).collect();
        lines += &format!("This body names, but the page does not have: {}\n", names.join(", "));
    }
    lines += &unshown_text(&unshown(&old.body, body, || confluence::contents(client, &found))?);

    Ok(steps(client, &found, vec![(lines, confluence::update(client.base, &found, body, note))]))
}

/// Moves the page, and with it those below, below `parent`. The server answers a place that cannot be with a 500 that
/// gives no reason.
/// Refuses if the page loses a restriction of who can view it, unless `allow_loss` is set: what others have read cannot be
/// taken back.
pub fn move_below(client: &Client<'_>, page: &Page, parent: &Page, allow_loss: bool) -> Result<Steps, Failure> {
    let found = confluence::find_page(client, page, &format!("space,version,ancestors,{RESTRICTIONS}"))?;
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
    if above(&found).last().is_some_and(|above| above["id"] == parent["id"]) {
        return Ok(no_change(client, &found, &format!("which is below {parent_name} already")));
    }
    confluence::refuse_other_space(&parent, &text(&found["space"]["key"]))?;
    let place: Vec<_> = above(&parent).chain([&parent]).collect();
    let lost = lost_restrictions(above(&found), &place);
    let lost = lost.map(|lost| format!("{lost}; the new place has no such restriction"));
    if let Some(lost) = lost.as_ref().filter(|_| !allow_loss) {
        return Err(Failure::refused(format!(
            "{lost}; nothing was changed; --allow-loss moves the page all the same, and all who can view the new place \
             can then view it and the pages below it"
        )));
    }
    let lost = lost.map_or(String::new(), |lost| format!("Lost: {lost}\n"));
    let mut put = confluence::next_version(client.base, &found);
    put.body["ancestors"] = json!([{"id": parent["id"]}]);
    let old = confluence::parent(&found).unwrap_or_else(|| "-".to_owned());
    let new = confluence::id_and_title(&parent);
    let line = format!("Parent: {old} -> {new} (the pages below move along)\n{lost}");
    Ok(steps(client, &found, vec![(line, put)]))
}

/// What to ask for with a page for `lost_restrictions`.
pub const RESTRICTIONS: &str = "restrictions.read.restrictions.user,restrictions.read.restrictions.group,\
                                ancestors.restrictions.read.restrictions.user,\
                                ancestors.restrictions.read.restrictions.group";

/// The pages above `page`, the nearest last.
pub fn above(page: &Value) -> impl Iterator<Item = &Value> {
    page["ancestors"].as_array().into_iter().flatten()
}

/// Who alone can view those of the `restricted` pages that are not above the new place too.
pub fn lost_restrictions<'a>(restricted: impl Iterator<Item = &'a Value>, place: &[&Value]) -> Option<String> {
    let lost = restricted.filter(|page| !place.iter().any(|above| above["id"] == page["id"]));
    let lost: Vec<_> = lost.filter_map(restriction).collect();
    (!lost.is_empty()).then(|| lost.join("; "))
}

/// Who alone can view the page by a restriction of its own, if it has one.
fn restriction(page: &Value) -> Option<String> {
    let name = confluence::id_and_title(page);
    let readers = |kind: &str| page["restrictions"]["read"]["restrictions"][kind]["results"].as_array();
    let (Some(users), Some(groups)) = (readers("user"), readers("group")) else {
        return Some(format!("the server does not say who can view page {name}"));
    };
    let groups = groups.iter().map(|group| format!("group {}", text(&group["name"])));
    let readers: Vec<_> = users.iter().map(confluence::user).chain(groups).collect();
    (!readers.is_empty()).then(|| format!("only {} can view page {name}", readers.join(", ")))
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
