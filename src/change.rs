//! The commands that `preview` shows and `write` sends. Both get their request here, so the two cannot differ.

use std::borrow::Borrow;
use std::path::Path;

use dc_markup::{Body, Draw, Image, Lost, markdown_to_storage, markdown_to_wiki};
use serde_json::{Map, Value, json};
use url::Url;

use crate::cli::{Change, ChangeIssue, ChangePage};
use crate::http::{Client, Failure, Method, Request};
use crate::parts::Output;
use crate::servers::Selected;
use crate::{confluence, jira, mermaid};

/// Sends the change. Without a client, shows what would be sent.
pub fn run(change: &Change, server: &Selected<'_>, client: Option<&Client<'_>>, json: bool) -> Result<Output, Failure> {
    let base = server.base;
    let printer = Printer { server, client, json };
    let to_storage: Convert<'_> =
        &|markdown, file, draw| markdown_to_storage(markdown, file, draw, server.confluence_macros);
    match change {
        Change::Issue(ChangeIssue::Create { project, kind, title, body_file, fields_file, .. }) => {
            let body = body_file.as_ref().map(|file| read(file, &markdown_to_wiki)).transpose()?;
            let more = fields_file.as_deref().map(read_fields).transpose()?.unwrap_or_default();
            let shown_more: String = more.iter().map(|(id, value)| format!("{id}: {value}\n")).collect();
            let post = jira::create(base, project, kind, title, body.as_ref().map(|body| body.text.as_str()), more);
            let description = body.as_ref().map_or(String::new(), |body| shown("Description", WIKI, body));
            let about =
                format!("New issue\nProject: {project}\nType: {kind}\nTitle: {title}\n{shown_more}{description}");
            let (lost, images) = body.map(|body| (body.lost, body.images)).unwrap_or_default();
            let send = |client: &Client<'_>| {
                create_then_attach(client, &post, &images, "issue", "key", jira::attachments_url).map_err(|failure| {
                    // Jira names each field that is missing or has a value that it does not take.
                    let note = "atldc read issue fields shows what a new issue needs and which values it takes";
                    if failure.status == Some(400) { failure.and(note) } else { failure }
                })
            };
            printer.finish(&post, &lost, &images, &about, send, |made| jira::made_issue_text(base, title, made))
        }
        Change::Issue(ChangeIssue::Comment { issue, body, .. }) => {
            let key = jira::key(issue).map_err(Failure::refused)?;
            let body = read(&body.body_file, &markdown_to_wiki)?;
            let post = jira::comment(base, &key, &body.text);
            let about = format!("New comment\nIssue: {key}\n{}", shown("Body", WIKI, &body));
            let send = |client: &Client<'_>| {
                let missing = jira::missing(client, &key, &body.images)?;
                create_comment(client, &post, &jira::attachments_url(base, &key), &missing)
            };
            let made = |made: &Value| jira::made_comment_text(base, &key, made);
            printer.finish(&post, &body.lost, &body.images, &about, send, made)
        }
        Change::Page(ChangePage::Create { space, title, parent, body, .. }) => {
            let parent = parent.as_ref().map(|parent| confluence::page(parent, base)).transpose();
            let parent = parent.map_err(Failure::refused)?;
            let body = read(&body.body_file, to_storage)?;
            let parent = parent.map(|parent| confluence::parent_id(client, &parent, space)).transpose()?;
            let post = confluence::create(base, space, title, parent.as_deref(), &body.text);
            let parent = parent.map_or(String::new(), |parent| format!("Parent: {parent}\n"));
            let about = format!("New page\nSpace: {space}\nTitle: {title}\n{parent}{}", shown("Body", STORAGE, &body));
            let send = |client: &Client<'_>| {
                confluence::refuse_unknown(client, server, &body.macros)?;
                if body.images.is_empty() {
                    return create(client, &post);
                }
                confluence::refuse_taken(client, space, title)?;
                create_page(client, &post, &body.images)
            };
            let made = |made: &Value| confluence::made_text("page", made);
            printer.finish(&post, &body.lost, &body.images, &about, send, made)
        }
        Change::Page(ChangePage::Comment { page, body, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let body = read(&body.body_file, to_storage)?;
            let page = confluence::page_id(client, &page)?;
            let post = confluence::comment(base, &page, &body.text);
            let about = format!("New comment\nPage: {page}\n{}", shown("Body", STORAGE, &body));
            let send = |client: &Client<'_>| {
                confluence::refuse_unknown(client, server, &body.macros)?;
                let missing = confluence::missing(client, &page, &body.images)?;
                create_comment(client, &post, &confluence::attachments_url(base, &page), &missing)
            };
            let made = |made: &Value| confluence::made_text("comment", made);
            printer.finish(&post, &body.lost, &body.images, &about, send, made)
        }
    }
}

type Convert<'a> = &'a dyn Fn(&str, &dyn Fn(&str) -> Option<Vec<u8>>, Draw<'_>) -> Result<Body, String>;

/// The body in `file`, or in stdin for `-`, in the format of the server. The images that it shows by a relative path are
/// beside `file`, or in the working directory.
fn read(file: &Path, convert: Convert<'_>) -> Result<Body, Failure> {
    let (name, markdown) = if file == Path::new("-") {
        ("stdin".to_owned(), std::io::read_to_string(std::io::stdin()))
    } else {
        (file.display().to_string(), std::fs::read_to_string(file))
    };
    let markdown = markdown.map_err(|e| Failure::refused(format!("cannot read {name}: {e}")))?;
    let dir = file.parent().unwrap_or(Path::new(""));
    let file = |path: &str| std::fs::read(dir.join(path)).ok();
    let body = convert(&markdown, &file, &mermaid::draw)
        .map_err(|e| Failure::refused(format!("cannot convert {name}: {e}")))?;
    if body.text.trim().is_empty() {
        return Err(Failure::refused(format!("the body from {name} is empty")));
    }
    Ok(body)
}

/// Fields of a new issue by id, without those that have an option of their own.
fn read_fields(file: &Path) -> Result<Map<String, Value>, Failure> {
    let name = file.display();
    let text = std::fs::read_to_string(file).map_err(|e| Failure::refused(format!("cannot read {name}: {e}")))?;
    let Value::Object(fields) =
        serde_json::from_str(&text).map_err(|e| Failure::refused(format!("{name} is not JSON: {e}")))?
    else {
        return Err(Failure::refused(format!("{name} is not a JSON object of fields by id")));
    };
    match jira::WITH_OPTION.iter().find(|(id, _)| fields.contains_key(*id)) {
        Some((id, option)) => Err(Failure::refused(format!("{name} has the field {id}; give it with {option}"))),
        None => Ok(fields),
    }
}

fn create(client: &Client<'_>, post: &Request) -> Result<Value, Failure> {
    let note = "it may have been created all the same, so check the server before you send it again";
    client.send(post).map_err(|failure| failure.if_unsure(note))
}

/// Publishes the page once it has its images, so that nobody sees it without them. With collaborative editing off,
/// Confluence takes the draft and its images, but answers 404 when it is to publish them. The page then comes first.
fn create_page(client: &Client<'_>, post: &Request, images: &[Image]) -> Result<Value, Failure> {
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
fn create_then_attach(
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
fn create_comment(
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

fn names(images: &[impl Borrow<Image>]) -> String {
    images.iter().map(|image| image.borrow().name.as_str()).collect::<Vec<_>>().join(", ")
}

const WIKI: &str = "Jira wiki markup";
const STORAGE: &str = "Confluence storage format";

fn shown(what: &str, format: &str, body: &Body) -> String {
    let note = if body.lost.is_empty() { String::new() } else { format!("; simplified: {}", body.lost) };
    let images: Vec<_> = body.images.iter().map(|i| format!("{} ({} bytes)", i.name, i.content.len())).collect();
    let images = if images.is_empty() { String::new() } else { format!("Attachments: {}\n", images.join(", ")) };
    format!("{images}\n{what} ({format}{note}):\n{}\n", body.text)
}

struct Printer<'a> {
    server: &'a Selected<'a>,
    client: Option<&'a Client<'a>>,
    json: bool,
}

impl Printer<'_> {
    /// `about` is the text of a preview, `send` sends `post` with the images, and `made` gives the text for its answer.
    fn finish(
        &self,
        post: &Request,
        lost: &Lost,
        images: &[Image],
        about: &str,
        send: impl FnOnce(&Client<'_>) -> Result<Value, Failure>,
        made: impl Fn(&Value) -> String,
    ) -> Result<Output, Failure> {
        let Selected { name, base, .. } = self.server;
        let simplified = (!lost.is_empty()).then(|| lost.to_string());
        let answer = self.client.map(send).transpose()?;
        let text = match (answer, self.json) {
            (None, true) => {
                let method = match post.method {
                    Method::Post => "POST",
                    Method::Put => "PUT",
                    Method::Delete => "DELETE",
                };
                let request = json!({"method": method, "url": post.url, "body": post.body});
                let images = images.iter().map(|image| match image.media_type {
                    "image/svg+xml" => json!({"name": image.name, "content": String::from_utf8_lossy(&image.content)}),
                    _ => json!({"name": image.name, "bytes": image.content.len()}),
                });
                let attachments: Vec<Value> = images.collect();
                let preview =
                    json!({"server": name, "request": request, "attachments": attachments, "simplified": simplified});
                crate::json_line(&preview)
            }
            (None, false) => {
                let first = "Preview: nothing was sent. The same command with write sends this to server";
                format!("{first} {name} at {base}\n\n{about}")
            }
            (Some(answer), true) => {
                crate::json_line(&json!({"server": name, "response": answer, "simplified": simplified}))
            }
            (Some(answer), false) => {
                let simplified = simplified.map_or(String::new(), |lost| format!("simplified: {lost}\n"));
                let attached = if images.is_empty() { String::new() } else { format!("attached: {}\n", names(images)) };
                format!("Created {} (server {name})\n{attached}{simplified}", made(&answer))
            }
        };
        Ok(Output { text, note: None })
    }
}
