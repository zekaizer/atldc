//! The requests of a change that takes several, and what a failure between them leaves.

use std::borrow::Borrow;

use dc_markup::Image;
use serde_json::Value;
use url::Url;

use crate::http::{Client, Failure, Request};
use crate::{confluence, jira};

/// Attaches the images and says if there were any.
pub fn attach_missing(client: &Client<'_>, attachments: &Url, missing: &[&Image]) -> Result<bool, Failure> {
    attach(client, attachments, missing).map(|()| !missing.is_empty())
}

pub fn create(client: &Client<'_>, post: &Request) -> Result<Value, Failure> {
    let note = "it may have been created all the same, so check the server before you send it again";
    client.send(post).map_err(|failure| failure.if_unsure(note))
}

/// Publishes the page once it has its images, so that nobody sees it without them. With collaborative editing off,
/// Confluence takes the draft and its images, but answers 404 when it is to publish them. The page then comes first.
pub fn create_page(client: &Client<'_>, post: &Request, images: &[Image]) -> Result<Value, Failure> {
    let note = "a draft of the page may have been created all the same, so look for it before you send it again";
    let draft = client.send(&confluence::draft(post)).map_err(|failure| failure.if_unsure(note))?;
    let id = draft["id"].as_str().unwrap_or("-");
    let left = format!(
        "the page is not published: finish or delete its draft {id} before you send it again, as that makes another"
    );
    let attachments = confluence::of_draft(confluence::attachments_url(client.base, id));
    attach(client, &attachments, images).map_err(|failure| failure.and(&left))?;
    let url = confluence::of_draft(confluence::page_url(client.base, id));
    let unsure = format!("page {id} may have been published all the same, so check it before you send it again");
    match client.send(&confluence::publish(post, url.clone())) {
        Err(failure) if failure.status == Some(404) => {
            client.send(&Request::delete(url)).map_err(|failure| failure.and(&left))?;
            create_then_attach(client, post, images, "page", "id", confluence::attachments_url)
        }
        answer => answer.map_err(|failure| {
            let note = if failure.unsure { &unsure } else { &left };
            failure.and(note)
        }),
    }
}

/// For a `kind` that can have images only once it is there. The answer names it in `field`, and `attachments` gives the URL
/// for the images of what has this name.
pub fn create_then_attach(
    client: &Client<'_>,
    post: &Request,
    images: &[Image],
    kind: &str,
    field: &str,
    attachments: fn(&Url, &str) -> Url,
) -> Result<Value, Failure> {
    let made = create(client, post).map_err(|failure| {
        if images.is_empty() { failure } else { failure.if_unsure("its images are not attached") }
    })?;
    let name = made[field].as_str().unwrap_or("-");
    let note = format!(
        "{kind} {name} was created, so do not create it again: look at its attachments and add what is missing"
    );
    attach(client, &attachments(client.base, name), images).map_err(|failure| failure.and(&note))?;
    Ok(made)
}

/// `missing` are the images of the comment that are not at `attachments` yet.
pub fn create_comment(
    client: &Client<'_>,
    post: &Request,
    attachments: &Url,
    missing: &[&Image],
) -> Result<Value, Failure> {
    let note = "the comment was not created; to send it again is safe, as images that are attached are skipped";
    attach(client, attachments, missing).map_err(|failure| failure.and(note))?;
    create(client, post).map_err(|failure| match failure.unsure {
        _ if missing.is_empty() => failure,
        true => failure.and("its images are attached"),
        false => failure.and("the images are attached, but the comment was not created"),
    })
}

/// Attaches the images one by one. A failure names those that are missing.
fn attach(client: &Client<'_>, url: &Url, images: &[impl Borrow<Image>]) -> Result<(), Failure> {
    for (index, image) in images.iter().map(Borrow::borrow).enumerate() {
        client.attach(url, image).map_err(|failure| {
            let missing = &images[index + usize::from(failure.unsure)..];
            let failure = failure.if_unsure(&format!("{} may have been attached all the same", image.name));
            if missing.is_empty() { failure } else { failure.and(&format!("not attached: {}", names(missing))) }
        })?;
    }
    Ok(())
}

pub fn names(images: &[impl Borrow<Image>]) -> String {
    images.iter().map(|image| jira::one_line(&image.borrow().name)).collect::<Vec<_>>().join(", ")
}
