//! A new page with the body, the attachments and the labels of another one.

use dc_markup::{Image, with_space_key};
use serde_json::Value;

use crate::attachments;
use crate::confluence::{self, Page, text};
use crate::http::{Client, Failure, Request};
use crate::jira::one_line;
use crate::pages;

/// All files are in the memory before the page is made, so that none can be missing on it.
const MOST_BYTES: u64 = 256 * 1024 * 1024;

pub struct Copy {
    pub post: Request,
    pub files: Vec<Image>,
    /// Confluence ignores labels that come with a new page, so they need a request of their own.
    pub labels: Vec<String>,
    /// The first lines of a preview.
    pub place: String,
    /// Where the copied page is.
    pub source_space: String,
    /// How many links of the body named no space, and got `source_space` for the new page in another one.
    pub links: usize,
    /// What the new page does not get.
    pub left: String,
}

/// The page `page` again with the title `title`, below `parent` or else in `space`, or else beside `page`. Reads everything
/// that the new page is to have. Refuses if the new page loses a restriction of who can view it, unless `allow_loss` is set:
/// what others have read cannot be taken back.
pub fn of(
    client: &Client<'_>,
    page: &Page,
    title: &str,
    space: Option<&str>,
    parent: Option<&Page>,
    allow_loss: bool,
) -> Result<Copy, Failure> {
    pages::refuse_blank(title)?;
    let expand = "body.storage,version,space,metadata.labels,\
                  restrictions.read.restrictions.user,restrictions.read.restrictions.group,\
                  ancestors.restrictions.read.restrictions.user,ancestors.restrictions.read.restrictions.group";
    let found = confluence::find_page(client, page, expand)?;
    pages::refuse_outside_tree(&found)?;
    let given = parent.map(|parent| confluence::find_page(client, parent, "space,ancestors")).transpose()?;
    given.as_ref().map_or(Ok(()), pages::refuse_outside_tree)?;
    let own = text(&found["space"]["key"]);
    let parents = given.as_ref().map(|parent| text(&parent["space"]["key"]));
    let space = space.map(str::to_owned).or(parents).unwrap_or_else(|| own.clone());
    given.as_ref().map_or(Ok(()), |parent| confluence::refuse_other_space(parent, &space))?;
    // The pages above the new one, whose restrictions it has too.
    let place: Vec<&Value> = match &given {
        Some(parent) => above(parent).chain([parent]).collect(),
        None => above(&found).filter(|_| space == own).collect(),
    };
    let parent = place.last();
    confluence::refuse_taken(client, &space, title, &Value::Null)?;
    let lost = above(&found).chain([&found]).filter(|page| !place.iter().any(|above| above["id"] == page["id"]));
    let lost: Vec<_> = lost.filter_map(restriction).collect();
    let lost = (!lost.is_empty()).then(|| format!("{}; a copy at this place has no such restriction", lost.join("; ")));
    if let Some(lost) = lost.as_ref().filter(|_| !allow_loss) {
        return Err(Failure::refused(format!(
            "{lost}; nothing was sent; --allow-loss copies the page all the same, and all who can view the new place \
             can then view the copy"
        )));
    }

    let (id, name, stored) = (text(&found["id"]), confluence::name(&found), confluence::stored(&found));
    let (body, links) = if space == own {
        (stored.to_owned(), 0)
    } else {
        with_space_key(stored, &own)
            .map_err(|e| Failure::refused(format!("cannot read the body of {name}: {e}; nothing was sent")))?
    };
    let files = files(client, &id)?;
    let parent_id = parent.map(|parent| text(&parent["id"]));
    let shown_parent = parent.map_or_else(|| "-".to_owned(), |parent| confluence::id_and_title(parent));
    Ok(Copy {
        post: confluence::create(client.base, &space, title, parent_id.as_deref(), &body),
        files,
        labels: confluence::labels(&found),
        place: format!(
            "Space: {}\nTitle: {}\nParent: {shown_parent}\nCopy of: {name}, version {}\n",
            one_line(&space),
            one_line(title),
            found["version"]["number"]
        ),
        source_space: own,
        links,
        left: format!(
            "comments, restrictions and earlier versions{}",
            lost.map_or(String::new(), |lost| format!("; {lost}"))
        ),
    })
}

/// The pages above `page`, the nearest last.
fn above(page: &Value) -> impl Iterator<Item = &Value> {
    page["ancestors"].as_array().into_iter().flatten()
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

/// All that is attached to the page. Refuses if a file could not be the same on another page.
fn files(client: &Client<'_>, page: &str) -> Result<Vec<Image>, Failure> {
    let attached = confluence::all_attachments(client, page)?;
    let url = confluence::page_link(client, page);
    let total: u64 = attached.iter().map(size).sum();
    if total > MOST_BYTES {
        return Err(Failure::refused(format!(
            "page {page} has {} attachments with {total} bytes, and atldc copies at most {MOST_BYTES}; a browser can \
             copy the page at {url}; nothing was sent",
            attached.len()
        )));
    }
    if let Some(changed) = attached.iter().find(|one| !attachments::is_kept(name(one))) {
        return Err(Failure::refused(format!(
            "the server may change the name of the attachment {:?}; rename it in a browser at {url}; nothing was sent",
            name(changed)
        )));
    }
    // The server gives the newest first, and the new page is to show them in the same order.
    attached.iter().rev().map(|one| file(client, page, one)).collect()
}

fn name(attachment: &Value) -> &str {
    attachment["title"].as_str().unwrap_or_default()
}

fn size(attachment: &Value) -> u64 {
    attachment["extensions"]["fileSize"].as_u64().unwrap_or_default()
}

fn file(client: &Client<'_>, page: &str, attachment: &Value) -> Result<Image, Failure> {
    let name = name(attachment);
    let mut content = Vec::new();
    let take = |piece: &[u8]| {
        content.extend_from_slice(piece);
        Ok(())
    };
    client
        .copy(&confluence::attachment_file(client, page, name), size(attachment), take)
        .map_err(|failure| failure.and(&format!("the attachment {name} cannot be copied; nothing was sent")))?;
    // It goes into the head of a request. An app can find its file by the type.
    let kind = attachment["extensions"]["mediaType"].as_str().filter(|kind| !kind.contains(char::is_control));
    let media_type = kind.unwrap_or(attachments::ANY_TYPE).to_owned().into();
    Ok(Image { name: name.to_owned(), media_type, content })
}
