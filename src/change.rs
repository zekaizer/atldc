//! The commands that `preview` shows and `write` sends. Both get their request here, so the two cannot differ.

use std::borrow::Borrow;
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::Path;

use dc_markup::{Body, Draw, Image, Lost, markdown_to_storage, markdown_to_wiki, own_images};
use serde_json::{Map, Value, json};
use url::Url;

use crate::cli::{Change, ChangeIssue, ChangePage, Replace};
use crate::http::{Client, Failure, Method, Request};
use crate::parts::Output;
use crate::servers::Selected;
use crate::{confluence, jira, mermaid};

/// A body on the server that a command replaces, or deletes with all that has it.
pub struct Old {
    /// `page 123 Notes`, for example.
    pub name: String,
    /// What a browser shows it at.
    pub url: Url,
    pub body: String,
    /// What `body` is written in.
    pub format: &'static str,
    /// What Markdown cannot hold of `body`.
    pub loss: Option<String>,
}

impl Old {
    /// Refuses if the body is not the one that was read. The refusal keeps the hash of the present one to itself: with it,
    /// the next call could skip the reading.
    fn check(&self, hash: &str) -> Result<(), Failure> {
        if crate::body_hash(&self.body) == hash {
            return Ok(());
        }
        let name = &self.name;
        Err(Failure::refused(format!("the body of {name} does not have the hash {hash}; {UNCHANGED}; read it again")))
    }
}

pub struct Attachment {
    /// Where a DELETE goes.
    pub url: Url,
    pub name: String,
}

/// What an issue or a page has.
#[derive(Default)]
pub struct Contents {
    pub attachments: Vec<Attachment>,
    /// One after the other, in the format of the server or in JSON. Neither changes the name of an image of atldc.
    pub texts: String,
}

impl Contents {
    /// The images that atldc attached and that no text has.
    fn unused(self) -> Vec<Attachment> {
        let is_own = |name: &str| own_images(name).contains(name);
        self.attachments.into_iter().filter(|a| is_own(&a.name) && !self.texts.contains(&a.name)).collect()
    }
}

/// The names of the images that nothing shows any more once `new` is in the place of `old`. `contents` gives what else is
/// there, and is asked only if there can be such an image.
fn unshown(old: &str, new: &str, contents: impl Fn() -> Result<Contents, Failure>) -> Result<Vec<String>, Failure> {
    let gone: BTreeSet<_> = own_images(old).into_iter().filter(|name| !new.contains(name)).collect();
    if gone.is_empty() {
        return Ok(Vec::new());
    }
    let unused: BTreeSet<_> = contents()?.unused().into_iter().map(|attachment| attachment.name).collect();
    Ok(unused.intersection(&gone).cloned().collect())
}

const UNCHANGED: &str = "nothing was changed";

/// Sends the change if `sends` is set. Else shows what would be sent, and connects only to look at what exists.
pub fn run<'a>(
    change: &Change,
    server: &Selected<'a>,
    connect: impl Fn() -> Result<Client<'a>, String>,
    sends: bool,
    json: bool,
) -> Result<Output, Failure> {
    let base = server.base;
    let connection = OnceCell::new();
    let connected = || match connection.get() {
        Some(client) => Ok(client),
        None => connect().map_err(Failure::refused).map(|client| connection.get_or_init(|| client)),
    };
    let client = if sends { Some(connected()?) } else { None };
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
            printer.finish(&post, &Report::of(&lost, &images), &about, send, |made| {
                jira::made_issue_text(base, title, made)
            })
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
            printer.finish(&post, &Report::of(&body.lost, &body.images), &about, send, made)
        }
        Change::Issue(ChangeIssue::Update { issue, body, replace, .. }) => {
            let key = jira::key(issue).map_err(Failure::refused)?;
            let body = read(&body.body_file, &markdown_to_wiki)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let contents = || jira::contents(base, &found, Some(jira::Without::Description));
            let request = jira::update(base, &key, &body.text);
            printer.replace(&old, replace, &request, &body, contents, |client| {
                attach_missing(client, &jira::attachments_url(base, &key), &jira::missing(client, &key, &body.images)?)
            })
        }
        Change::Issue(ChangeIssue::UpdateComment { issue, comment, body, replace, .. }) => {
            let key = jira::key(issue).map_err(Failure::refused)?;
            let body = read(&body.body_file, &markdown_to_wiki)?;
            let (found, old) = jira::old_comment(connected()?, &key, comment)?;
            let contents = || jira::contents(base, &found, Some(jira::Without::Comment(comment)));
            let request = jira::update_comment(base, &key, comment, &body.text);
            printer.replace(&old, replace, &request, &body, contents, |client| {
                attach_missing(client, &jira::attachments_url(base, &key), &jira::missing(client, &key, &body.images)?)
            })
        }
        Change::Issue(ChangeIssue::Delete { issue, body_hash, .. }) => {
            let key = jira::key(issue).map_err(Failure::refused)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let effect = format!("{FOR_GOOD} {}", jira::goes_with(&found));
            printer.delete(&old, body_hash, jira::issue_url(base, &key), &effect, || Ok(Contents::default()))
        }
        Change::Issue(ChangeIssue::DeleteComment { issue, comment, body_hash, .. }) => {
            let key = jira::key(issue).map_err(Failure::refused)?;
            let (found, old) = jira::old_comment(connected()?, &key, comment)?;
            let contents = || jira::contents(base, &found, Some(jira::Without::Comment(comment)));
            printer.delete(&old, body_hash, jira::comment_url(base, &key, comment), FOR_GOOD, contents)
        }
        Change::Issue(ChangeIssue::DeleteUnusedImages { issue, .. }) => {
            let key = jira::key(issue).map_err(Failure::refused)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let unused = jira::contents(base, &found, None)?.unused();
            printer.delete_images(&old.name, "Nothing can bring them back.", &unused)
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
            printer.finish(&post, &Report::of(&body.lost, &body.images), &about, send, made)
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
            printer.finish(&post, &Report::of(&body.lost, &body.images), &about, send, made)
        }
        Change::Page(ChangePage::Update { page, body, replace, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let body = read(&body.body_file, to_storage)?;
            let (found, old) = confluence::old_page(connected()?, &page, server.confluence_macros)?;
            let id = found["id"].as_str().unwrap_or("-");
            let contents = || confluence::contents(connected()?, id, Some(id));
            let request = confluence::update(base, &found, &body.text);
            printer.replace(&old, replace, &request, &body, contents, |client| {
                confluence::refuse_unknown(client, server, &body.macros)?;
                let missing = confluence::missing(client, id, &body.images)?;
                attach_missing(client, &confluence::attachments_url(base, id), &missing)
            })
        }
        Change::Page(ChangePage::UpdateComment { page, comment, body, replace, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let body = read(&body.body_file, to_storage)?;
            let (found, old) = confluence::old_comment(connected()?, &page, comment, server.confluence_macros)?;
            let id = found["container"]["id"].as_str().unwrap_or("-");
            let contents = || confluence::contents(connected()?, id, Some(comment));
            let request = confluence::update(base, &found, &body.text);
            printer.replace(&old, replace, &request, &body, contents, |client| {
                confluence::refuse_unknown(client, server, &body.macros)?;
                let missing = confluence::missing(client, id, &body.images)?;
                attach_missing(client, &confluence::attachments_url(base, id), &missing)
            })
        }
        Change::Page(ChangePage::Delete { page, body_hash, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let (found, old) = confluence::old_page(connected()?, &page, server.confluence_macros)?;
            let space = found["space"]["key"].as_str().unwrap_or("-");
            let effect = format!("It goes to the trash of space {space}, and the pages below it stay.");
            printer.delete(&old, body_hash, confluence::url_of(base, &found), &effect, || Ok(Contents::default()))
        }
        Change::Page(ChangePage::DeleteComment { page, comment, body_hash, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let (found, old) = confluence::old_comment(connected()?, &page, comment, server.confluence_macros)?;
            let id = found["container"]["id"].as_str().unwrap_or("-");
            let contents = || confluence::contents(connected()?, id, Some(comment));
            let effect = format!("{FOR_GOOD} The replies to it stay.");
            printer.delete(&old, body_hash, confluence::url_of(base, &found), &effect, contents)
        }
        Change::Page(ChangePage::DeleteUnusedImages { page, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let (found, old) = confluence::old_page(connected()?, &page, server.confluence_macros)?;
            let unused = confluence::contents(connected()?, found["id"].as_str().unwrap_or("-"), None)?.unused();
            let space = found["space"]["key"].as_str().unwrap_or("-");
            let effect = format!(
                "They go to the trash of space {space}. Old versions of the page and other pages lose them too."
            );
            printer.delete_images(&old.name, &effect, &unused)
        }
    }
}

const FOR_GOOD: &str = "Nothing can bring it back.";

/// Attaches the images and says if there were any.
fn attach_missing(client: &Client<'_>, attachments: &Url, missing: &[&Image]) -> Result<bool, Failure> {
    attach(client, attachments, missing).map(|()| !missing.is_empty())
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

pub const WIKI: &str = "Jira wiki markup";
pub const STORAGE: &str = "Confluence storage format";

fn shown(what: &str, format: &str, body: &Body) -> String {
    let note = if body.lost.is_empty() { String::new() } else { format!("; simplified: {}", body.lost) };
    let images: Vec<_> = body.images.iter().map(|i| format!("{} ({} bytes)", i.name, i.content.len())).collect();
    let images = if images.is_empty() { String::new() } else { format!("Attachments: {}\n", images.join(", ")) };
    format!("{images}\n{what} ({format}{note}):\n{}\n", body.text)
}

/// What a change means beside its body.
struct Report<'a> {
    /// What the new body does not have.
    lost: &'a Lost,
    /// Those of the new body.
    images: &'a [Image],
    /// The images that nothing shows any more.
    unshown: &'a [String],
}

impl<'a> Report<'a> {
    fn of(lost: &'a Lost, images: &'a [Image]) -> Self {
        Self { lost, images, unshown: &[] }
    }
}

fn unshown_text(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let names = names.join(", ");
    format!("no longer shown, but still attached: {names}; delete-unused-images deletes such images\n")
}

/// The first line of a preview.
fn preview(not_done: &str, server: &str, base: &Url) -> String {
    format!("Preview: nothing was {not_done}. The same command with write sends this to server {server} at {base}")
}

struct Printer<'a> {
    server: &'a Selected<'a>,
    client: Option<&'a Client<'a>>,
    json: bool,
}

impl Printer<'_> {
    /// Deletes what has the body `old` and is at `url`, if that is what the caller has read. `effect` says what else that
    /// means, and `contents` gives what stays if images can stay.
    fn delete(
        &self,
        old: &Old,
        hash: &str,
        url: Url,
        effect: &str,
        contents: impl Fn() -> Result<Contents, Failure>,
    ) -> Result<Output, Failure> {
        let Old { name, body, format, .. } = old;
        old.check(hash)?;
        let unshown = &unshown(body, "", contents)?;
        let request = Request::delete(url);
        let effect = format!("{effect}\n{}", unshown_text(unshown));
        let about = format!("Deletion of {name}\n{effect}\nBody ({format}):\n{body}\n");
        let send = |client: &Client<'_>| {
            client.send(&request).map_err(|failure| {
                let done = if failure.unsure { "may have been deleted all the same" } else { "was not deleted" };
                failure.and(&format!("{name} {done}"))
            })
        };
        let report = Report { lost: &Lost::default(), images: &[], unshown };
        self.finish(&request, &report, &about, send, |_| name.clone())
    }

    /// Deletes `unused`, which are images of `name`, one by one.
    fn delete_images(&self, name: &str, effect: &str, unused: &[Attachment]) -> Result<Output, Failure> {
        let Selected { name: server, base, .. } = self.server;
        let names: Vec<_> = unused.iter().map(|image| image.name.as_str()).collect();
        for (index, image) in unused.iter().enumerate() {
            let Some(client) = self.client else { break };
            client.send(&Request::delete(image.url.clone())).map_err(|failure| {
                let left = &names[index + usize::from(failure.unsure)..];
                let mut failure = failure.if_unsure(&format!("{} may have been deleted all the same", image.name));
                for (what, names) in [("deleted", &names[..index]), ("not deleted", left)] {
                    if !names.is_empty() {
                        failure = failure.and(&format!("{what}: {}", names.join(", ")));
                    }
                }
                failure
            })?;
        }
        let count = format!("{} unused image{} of {name}", names.len(), if names.len() == 1 { "" } else { "s" });
        let list: String = names.iter().map(|name| format!("{name}\n")).collect();
        let text = match (self.client, self.json) {
            (None, true) => {
                let request = |image: &Attachment| json!({"method": "DELETE", "url": image.url});
                let requests: Vec<_> = unused.iter().map(request).collect();
                crate::json_line(&json!({"server": server, "requests": requests, "images": names}))
            }
            (Some(_), true) => crate::json_line(&json!({"server": server, "deleted": names})),
            _ if names.is_empty() => format!("No unused images of {name} (server {server})\n"),
            (None, false) => {
                format!("{}\n\nDeletion of {count}\n{effect}\n\n{list}", preview("changed", server, base))
            }
            (Some(_), false) => format!("Deleted {count} (server {server})\n{list}"),
        };
        Ok(Output { text, note: None })
    }

    /// Puts `body` in place of `old`, if that is what the caller has read. `contents` gives what else is there, and `prepare`
    /// does what comes before `request` and says if it attached images.
    fn replace(
        &self,
        old: &Old,
        replace: &Replace,
        request: &Request,
        body: &Body,
        contents: impl Fn() -> Result<Contents, Failure>,
        prepare: impl Fn(&Client<'_>) -> Result<bool, Failure>,
    ) -> Result<Output, Failure> {
        let name = &old.name;
        old.check(&replace.body_hash)?;
        let loss = match &old.loss {
            None => String::new(),
            Some(loss) if replace.allow_loss => format!("Removes what Markdown cannot hold: {loss}\n"),
            Some(loss) => {
                return Err(Failure::refused(format!(
                    "the body of {name} has what Markdown cannot hold: {loss}; {UNCHANGED}; --allow-loss replaces it \
                     all the same"
                )));
            }
        };
        let unshown = &unshown(&old.body, &body.text, contents)?;
        let (unshown_text, new) = (unshown_text(unshown), shown("New body", old.format, body));
        let about = format!("Change of {name}\n{loss}{unshown_text}{new}");
        let send = |client: &Client<'_>| {
            let note =
                format!("{name} was not changed; to send it again is safe, as images that are attached are skipped");
            let has_attached = prepare(client).map_err(|failure| failure.and(&note))?;
            client.send(request).map_err(|failure| {
                let failure = if has_attached { failure.and("its new images are attached") } else { failure };
                match failure.status {
                    _ if failure.unsure => {
                        failure.and(&format!("{name} may have been changed all the same, so read it again"))
                    }
                    // Of Confluence only: the version is not the next one any more.
                    Some(409) => {
                        let code = if has_attached { failure.code } else { Failure::REFUSED };
                        let note = format!("somebody else was faster, so {name} was not changed; read it again");
                        Failure { code, ..failure }.and(&note)
                    }
                    _ => failure.and(&format!("{name} was not changed")),
                }
            })
        };
        let report = Report { lost: &body.lost, images: &body.images, unshown };
        self.finish(request, &report, &about, send, |_| format!("{name}\n{}", old.url))
    }

    /// `about` is the text of a preview, `send` sends `post` with the images, and `made` gives the text for its answer.
    fn finish(
        &self,
        post: &Request,
        report: &Report<'_>,
        about: &str,
        send: impl FnOnce(&Client<'_>) -> Result<Value, Failure>,
        made: impl Fn(&Value) -> String,
    ) -> Result<Output, Failure> {
        let Selected { name, base, .. } = self.server;
        let Report { lost, images, unshown } = report;
        let simplified = (!lost.is_empty()).then(|| lost.to_string());
        let answer = self.client.map(send).transpose()?;
        let is_new = matches!(post.method, Method::Post);
        let line = |mut out: Value| {
            if !is_new {
                out["unshown"] = json!(unshown);
            }
            crate::json_line(&out)
        };
        let text = match (answer, self.json) {
            (None, true) => {
                let method = match post.method {
                    Method::Post => "POST",
                    Method::Put => "PUT",
                    Method::Delete => "DELETE",
                };
                let mut request = json!({"method": method, "url": post.url});
                if !post.body.is_null() {
                    request["body"] = post.body.clone();
                }
                let images = images.iter().map(|image| match image.media_type {
                    "image/svg+xml" => json!({"name": image.name, "content": String::from_utf8_lossy(&image.content)}),
                    _ => json!({"name": image.name, "bytes": image.content.len()}),
                });
                let attachments: Vec<Value> = images.collect();
                line(json!({"server": name, "request": request, "attachments": attachments, "simplified": simplified}))
            }
            (None, false) => {
                // For a change of what exists, the server was asked for it.
                let not_done = if is_new { "sent" } else { "changed" };
                format!("{}\n\n{about}", preview(not_done, name, base))
            }
            (Some(answer), true) => line(json!({"server": name, "response": answer, "simplified": simplified})),
            (Some(answer), false) => {
                let simplified = simplified.map_or(String::new(), |lost| format!("simplified: {lost}\n"));
                let attached = if images.is_empty() { String::new() } else { format!("attached: {}\n", names(images)) };
                let done = match post.method {
                    Method::Post => "Created",
                    Method::Put => "Changed",
                    Method::Delete => "Deleted",
                };
                format!("{done} {} (server {name})\n{attached}{simplified}{}", made(&answer), unshown_text(unshown))
            }
        };
        Ok(Output { text, note: None })
    }
}
