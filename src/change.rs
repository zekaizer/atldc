//! The commands that `preview` shows and `write` sends. Both get their request here, so the two cannot differ.

use std::borrow::Borrow;
use std::cell::{LazyCell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dc_markup::{
    Body, Changed, Draw, Image, Lost, Stored, USER_KEY, change_storage, markdown_to_storage, markdown_to_wiki,
    own_images,
};
use serde_json::{Map, Value, json};
use url::Url;

use crate::cli::{Change, ChangeIssue, ChangePage, Replace};
use crate::copy::{self, Copy};
use crate::fields::Boards;
use crate::http::{Client, Failure, Method, Request};
use crate::parts::Output;
use crate::servers::Selected;
use crate::{attachments, confluence, fields, jira, links, mermaid, pages, theme, worklog};

/// A body on the server that a command replaces, or deletes with all that has it.
pub struct Old {
    /// `page 123 Notes`, for example.
    pub name: String,
    /// What a browser shows it at.
    pub url: Url,
    pub body: String,
    /// What `body` is written in.
    pub format: &'static str,
    /// What Markdown cannot hold of the parts of `body` that a change replaces.
    pub loss: Option<String>,
    /// What Markdown cannot hold and is gone together with its text.
    pub removed: Option<String>,
    /// As in `dc_markup::Changed`.
    pub broken_links: BTreeSet<String>,
    /// Who `body` mentions, as in `dc_markup::Body`. Empty for a page and its comments, where `change_storage` compares them.
    pub users: BTreeSet<String>,
}

impl Old {
    /// Refuses if the body is not the one that was read. The refusal keeps the hash of the present one to itself: with it,
    /// the next call could skip the reading.
    pub fn check(&self, hash: &str) -> Result<(), Failure> {
        if crate::body_hash(&self.body) == hash {
            return Ok(());
        }
        let name = &self.name;
        Err(Failure::refused(format!("the body of {name} does not have the hash {hash}; {UNCHANGED}; read it again")))
    }
}

/// Changes that have no text, one for each request.
pub struct Steps {
    /// `issue PROJ-1 Login fails`, for example.
    pub name: String,
    /// What a browser shows it at.
    pub url: Url,
    /// What the request changes, with a line for each `NAME: old -> new`. None if all is as it is to be, and `name` then
    /// says why.
    pub steps: Vec<(String, Request)>,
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
    /// In the format of the server or in JSON. Neither changes the name of an image of atldc.
    pub texts: Vec<String>,
}

impl Contents {
    /// The images that atldc attached and that no text has.
    fn unused(self) -> Vec<Attachment> {
        let is_own = |name: &str| own_images(name).contains(name);
        let is_shown = |name: &str| self.texts.iter().any(|text| text.contains(name));
        self.attachments.into_iter().filter(|a| is_own(&a.name) && !is_shown(&a.name)).collect()
    }
}

/// The names of the images that nothing shows any more once `new` is in the place of `old`. `contents` gives what is
/// there now, and is asked only if there can be such an image.
pub fn unshown(old: &str, new: &str, contents: impl Fn() -> Result<Contents, Failure>) -> Result<Vec<String>, Failure> {
    let gone: Vec<_> = own_images(old).into_iter().filter(|name| !new.contains(name)).collect();
    if gone.is_empty() {
        return Ok(Vec::new());
    }
    let mut contents = contents()?;
    // A text that somebody has just changed is not `old` any more, and what it shows stays.
    if let Some(at) = contents.texts.iter().position(|text| text == old) {
        contents.texts.swap_remove(at);
    }
    let unused = contents.unused();
    Ok(gone.into_iter().filter(|name| unused.iter().any(|image| image.name == *name)).collect())
}

pub const UNCHANGED: &str = "nothing was changed";

/// Sends the change if `sends` is set. Else shows what would be sent, and connects only to look at what exists.
pub fn run<'a>(
    change: &Change,
    server: &Selected<'a>,
    connect: impl FnOnce() -> Result<Client<'a>, String>,
    sends: bool,
    json: bool,
) -> Result<Output, Failure> {
    let base = server.base;
    let connection = LazyCell::new(connect);
    let connected = || connection.as_ref().map_err(|e| Failure::refused(e.clone()));
    let client = if sends { Some(connected()?) } else { None };
    let printer = Printer { server, client, json };
    let to_storage: Convert<'_> =
        &|markdown, file, draw| markdown_to_storage(markdown, file, draw, server.confluence_macros, &theme::MARKUP);
    let to_wiki: Convert<'_> = &|markdown, file, draw| markdown_to_wiki(markdown, file, draw, &theme::MARKUP);
    // The description of an issue or a comment on it.
    let replace_text = |key: &str, (found, old): &(Value, Old), replace: &Replace, request: &Request, body: &Body| {
        old.check(&replace.body_hash)?;
        printer.replace(
            old,
            replace,
            request,
            body,
            || jira::contents(connected()?, found),
            |client| {
                jira::refuse_unknown_users(client, body.users.difference(&old.users))?;
                attach_missing(client, &jira::attachments_url(base, key), &jira::missing(found, &body.images))
            },
        )
    };
    // A page or a comment on it. Its images are asked for only if the body is the one that was read.
    let replace_content = |(found, old): (Value, Old), replace: &Replace, text: &Text, note: Option<&str>| {
        old.check(&replace.body_hash)?;
        let client = connected()?;
        let page = confluence::page_of(&found);
        let failed = RefCell::new(None);
        let attachment = |name: &str| {
            if failed.borrow().is_some() {
                return None;
            }
            let content = confluence::attachment_content(client, page, name);
            content.unwrap_or_else(|failure| {
                failed.replace(Some(failure));
                None
            })
        };
        let (space, macros) = (confluence::space_of(&found), server.confluence_macros);
        let names = confluence::Names::new(Some(client), std::slice::from_ref(&found));
        let users = |key: &str| names.name(key);
        let stored = Stored { storage: &old.body, base, space, attachment: &attachment, users: &users };
        let (mut loss, mut gone, mut broken) = (None, None, BTreeSet::new());
        let body = text.convert(|markdown, file, draw| {
            let Changed { body, lost, removed, broken_links } =
                change_storage(&stored, markdown, file, draw, macros, &theme::MARKUP)?;
            loss = (!lost.is_empty()).then(|| lost.to_string());
            gone = (!removed.is_empty()).then(|| removed.to_string());
            broken = broken_links;
            Ok(body)
        });
        if let Some(failure) = failed.take() {
            return Err(failure);
        }
        let (body, old) = (&body?, &Old { loss, removed: gone, broken_links: broken, format: CHANGED_STORAGE, ..old });
        let mut new_names = body.users.iter().filter(|user| !user.starts_with(USER_KEY));
        if let (Some(failure), Some(name)) = (names.failure.take(), new_names.next()) {
            let note = format!("so it is open if {} mentions [~{name}] already; {UNCHANGED}", old.name);
            return Err(failure.and(&note));
        }
        let contents = || confluence::contents(connected()?, &found);
        let put = confluence::update(base, &found, &body.text, note);
        printer.replace(old, replace, &put, body, contents, |client| {
            confluence::refuse_unknown(client, server, &body.macros)?;
            confluence::refuse_unknown_users(client, &body.users)?;
            let missing = confluence::missing(client, page, &body.images)?;
            attach_missing(client, &confluence::attachments_url(base, page), &missing)
        })
    };
    match change {
        Change::Issue(ChangeIssue::Create { project, kind, title, parent, body_file, set, fields_file, .. }) => {
            let parent = parent.as_deref().map(jira::key).transpose()?;
            let body = body_file.as_ref().map(|file| read(file)?.convert(to_wiki)).transpose()?;
            let mut more = fields_file.as_deref().map(read_fields).transpose()?.unwrap_or_default();
            let mut shown_more: String = more.iter().map(|(id, value)| format!("{id}: {value}\n")).collect();
            if let Some(parent) = &parent {
                shown_more.insert_str(0, &format!("Parent: {parent}\n"));
                more.insert("parent".to_owned(), json!({"key": parent}));
            }
            let mut post = jira::create(base, project, kind, title, body.as_ref().map(|body| body.text.as_str()), more);
            let (lines, lost) = if set.is_empty() {
                <(String, Lost)>::default()
            } else {
                fields::add_to_new(connected()?, project, kind, set, &mut post.body)?
            };
            shown_more += &lines;
            let description = body.as_ref().map_or(String::new(), |body| shown("Description", WIKI, body));
            let about =
                format!("New issue\nProject: {project}\nType: {kind}\nTitle: {title}\n{shown_more}{description}");
            let mut body = body.unwrap_or_default();
            body.lost.extend(lost);
            let send = |client: &Client<'_>| {
                jira::refuse_unknown_users(client, &body.users)?;
                create_then_attach(client, &post, &body.images, "issue", "key", jira::attachments_url).map_err(
                    |failure| {
                        // Jira names each field that is missing or has a value that it does not take.
                        let note = "atldc read issue fields shows what a new issue needs and which values it takes";
                        match (failure.status, &parent) {
                            (Some(400), _) => failure.and(note),
                            // The answer does not say what is not there.
                            (Some(404), Some(parent)) => failure.and(&format!("the parent is {parent}")),
                            _ => failure,
                        }
                    },
                )
            };
            printer.finish(&post, &body, &Effects::default(), &about, send, |made| {
                jira::made_issue_text(base, title, made)
            })
        }
        Change::Issue(ChangeIssue::Comment { issue, body, .. }) => {
            let key = jira::key(issue)?;
            let body = read(&body.body_file)?.convert(to_wiki)?;
            let post = jira::comment(base, &key, &body.text);
            let about = format!("New comment\nIssue: {key}\n{}", shown("Body", WIKI, &body));
            let send = |client: &Client<'_>| {
                jira::refuse_unknown_users(client, &body.users)?;
                let issue = if body.images.is_empty() { Value::Null } else { jira::with_attachments(client, &key)? };
                let missing = jira::missing(&issue, &body.images);
                create_comment(client, &post, &jira::attachments_url(base, &key), &missing)
            };
            let made = |made: &Value| jira::made_comment_text(base, &key, made);
            printer.finish(&post, &body, &Effects::default(), &about, send, made)
        }
        Change::Issue(ChangeIssue::LogWork { issue, time, started, body_file, .. }) => {
            let key = jira::key(issue)?;
            let body = body_file.as_ref().map(|file| read(file)?.convert(to_wiki)).transpose()?;
            let comment = body.as_ref().map_or(String::new(), |body| shown("Comment", WIKI, body));
            let body = body.unwrap_or_default();
            if !body.images.is_empty() {
                let message = "the comment of logged work can have no images or diagrams; add them with issue comment";
                return Err(Failure::refused(message.to_owned()));
            }
            let post = worklog::log(base, &key, time, started.as_deref(), &body.text);
            let started = started.as_deref().unwrap_or("now");
            // Without an estimate, Jira makes it 0.
            let estimate = "Remaining Estimate: less this time, but not under 0m";
            let about = format!("New work log\nIssue: {key}\nTime: {time}\nStarted: {started}\n{estimate}\n{comment}");
            let send = |client: &Client<'_>| {
                jira::refuse_unknown_users(client, &body.users)?;
                create(client, &post)
            };
            printer.finish(&post, &body, &Effects::default(), &about, send, |made| worklog::made_text(base, &key, made))
        }
        Change::Issue(ChangeIssue::Update { issue, replace, .. }) => {
            let key = jira::key(issue)?;
            let body = read(&replace.body.body_file)?.convert(to_wiki)?;
            let old = jira::old_issue(connected()?, &key)?;
            replace_text(&key, &old, replace, &jira::update(base, &key, &body.text), &body)
        }
        Change::Issue(ChangeIssue::UpdateComment { issue, comment, replace, .. }) => {
            let key = jira::key(issue)?;
            let body = read(&replace.body.body_file)?.convert(to_wiki)?;
            let old = jira::old_comment(connected()?, &key, comment)?;
            replace_text(&key, &old, replace, &jira::update_comment(base, &key, comment, &body.text), &body)
        }
        Change::Issue(ChangeIssue::Transition { issue, to, set, .. }) => {
            let (client, boards) = (connected()?, Boards::default());
            printer.steps(&each(issue, |key| fields::transition(client, &boards, key, to, set))?)
        }
        Change::Issue(ChangeIssue::Edit { issue, entries, .. }) => {
            let (client, boards) = (connected()?, Boards::default());
            printer.steps(&each(issue, |key| fields::edit(client, &boards, key, entries))?)
        }
        Change::Issue(ChangeIssue::Attach { issue, file, .. }) => {
            let key = jira::key(issue)?;
            let files = attachments::read(file)?;
            printer.steps(&[attachments::to_issue(connected()?, &key, files)?])
        }
        Change::Issue(ChangeIssue::Rank { issue, place, .. }) => {
            let client = connected()?;
            // The command has one of the two.
            let (is_before, other) = (place.before.is_some(), place.before.as_ref().or(place.after.as_ref()));
            let key = jira::key(other.map_or("", String::as_str))?;
            let named = |failure: Failure| Failure { message: format!("{key}: {}", failure.message), ..failure };
            let other = jira::with_summary(client, &key).map_err(named)?;
            let mut last = other.clone();
            printer.steps(&each(issue, |key| {
                let issue = jira::with_summary(client, key)?;
                let steps = jira::rank(base, &issue, is_before, &last, &other)?;
                // The next one goes after this one, so that they stay in the order given.
                if !is_before {
                    last = issue;
                }
                Ok(steps)
            })?)
        }
        Change::Issue(ChangeIssue::Link { issue, relation, other, .. }) => {
            let (key, other) = (jira::key(issue)?, jira::key(other)?);
            printer.steps(&[links::link(connected()?, &key, relation, &other)?])
        }
        Change::Issue(ChangeIssue::Unlink { issue, relation, other, .. }) => {
            let (key, other) = (jira::key(issue)?, jira::key(other)?);
            printer.steps(&[links::unlink(connected()?, &key, relation, &other)?])
        }
        Change::Issue(ChangeIssue::LinkUrl { issue, url, title, .. }) => {
            printer.steps(&[links::link_url(connected()?, &jira::key(issue)?, url, title.as_deref())?])
        }
        Change::Issue(ChangeIssue::UnlinkUrl { issue, url, .. }) => {
            printer.steps(&[links::unlink_url(connected()?, &jira::key(issue)?, url)?])
        }
        Change::Issue(ChangeIssue::Delete { issue, body_hash, .. }) => {
            let key = jira::key(issue)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let effect = format!("{FOR_GOOD} {}", jira::goes_with(&found));
            printer.delete(&old, body_hash, jira::issue_url(base, &key), &effect, || Ok(Contents::default()))
        }
        Change::Issue(ChangeIssue::DeleteComment { issue, comment, body_hash, .. }) => {
            let key = jira::key(issue)?;
            let (found, old) = jira::old_comment(connected()?, &key, comment)?;
            let contents = || jira::contents(connected()?, &found);
            printer.delete(&old, body_hash, jira::comment_url(base, &key, comment), FOR_GOOD, contents)
        }
        Change::Issue(ChangeIssue::DeleteAttachment { issue, name, .. }) => {
            let key = jira::key(issue)?;
            printer.steps(&[attachments::delete_from_issue(connected()?, &key, name)?])
        }
        Change::Issue(ChangeIssue::DeleteUnusedImages { issue, .. }) => {
            let key = jira::key(issue)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let unused = jira::contents(connected()?, &found)?.unused();
            printer.delete_images(&old.name, "Nothing can bring them back.", &unused)
        }
        Change::Page(ChangePage::Create { space, title, parent, body, .. }) => {
            let parent = parent.as_ref().map(|parent| confluence::page(parent, base)).transpose()?;
            let body = read(&body.body_file)?.convert(to_storage)?;
            let parent = parent.map(|parent| confluence::parent_id(client, &parent, space)).transpose()?;
            let post = confluence::create(base, space, title, parent.as_deref(), &body.text);
            let parent = parent.map_or(String::new(), |parent| format!("Parent: {parent}\n"));
            let about = format!("New page\nSpace: {space}\nTitle: {title}\n{parent}{}", shown("Body", STORAGE, &body));
            let send = |client: &Client<'_>| {
                confluence::refuse_unknown(client, server, &body.macros)?;
                confluence::refuse_unknown_users(client, &body.users)?;
                if body.images.is_empty() {
                    return create(client, &post);
                }
                // Only publishing would fail, and leave the draft behind.
                confluence::refuse_taken(client, space, title, &Value::Null)?;
                create_page(client, &post, &body.images)
            };
            let made = |made: &Value| confluence::made_text("page", made);
            printer.finish(&post, &body, &Effects::default(), &about, send, made)
        }
        Change::Page(ChangePage::Copy { page, title, space, parent, allow_loss, .. }) => {
            let page = confluence::page(page, base)?;
            let parent = parent.as_ref().map(|parent| confluence::page(parent, base)).transpose()?;
            printer.copy(&copy::of(connected()?, &page, title, space.as_deref(), parent.as_ref(), *allow_loss)?)
        }
        Change::Page(ChangePage::Comment { page, reply_to, body, .. }) => {
            let page = confluence::page(page, base)?;
            let body = read(&body.body_file)?.convert(to_storage)?;
            let find = |id: &String| confluence::show_comment(connected()?, &page, id);
            let answered = reply_to.as_ref().map(find).transpose()?;
            let page = match &answered {
                Some(comment) => confluence::page_of(comment).to_owned(),
                None => confluence::page_id(client, &page)?,
            };
            let post = confluence::comment(base, &page, answered.as_ref(), &body.text);
            let reply = answered.map_or(String::new(), |comment| {
                format!("Reply to: {}, {}\n", confluence::text(&comment["id"]), confluence::origin(&comment))
            });
            let about = format!("New comment\nPage: {page}\n{reply}{}", shown("Body", STORAGE, &body));
            let send = |client: &Client<'_>| {
                confluence::refuse_unknown(client, server, &body.macros)?;
                confluence::refuse_unknown_users(client, &body.users)?;
                let missing = confluence::missing(client, &page, &body.images)?;
                create_comment(client, &post, &confluence::attachments_url(base, &page), &missing)
            };
            let made = |made: &Value| confluence::made_text("comment", made);
            printer.finish(&post, &body, &Effects::default(), &about, send, made)
        }
        Change::Page(ChangePage::Update { page, replace, note, .. }) => {
            let page = confluence::page(page, base)?;
            let text = read(&replace.body.body_file)?;
            replace_content(confluence::old_page(connected()?, &page)?, replace, &text, note.as_deref())
        }
        Change::Page(ChangePage::UpdateComment { page, comment, replace, .. }) => {
            let page = confluence::page(page, base)?;
            let text = read(&replace.body.body_file)?;
            replace_content(confluence::old_comment(connected()?, &page, comment)?, replace, &text, None)
        }
        Change::Page(ChangePage::Restore { page, version, body_hash, note, .. }) => {
            let page = confluence::page(page, base)?;
            printer.steps(&[pages::restore(connected()?, &page, *version, body_hash, note.as_deref())?])
        }
        Change::Page(ChangePage::Rename { page, title, .. }) => {
            let page = confluence::page(page, base)?;
            printer.steps(&[pages::rename(connected()?, &page, title)?])
        }
        Change::Page(ChangePage::Move { page, parent, allow_loss, .. }) => {
            let (page, parent) = (confluence::page(page, base)?, confluence::page(parent, base)?);
            printer.steps(&[pages::move_below(connected()?, &page, &parent, *allow_loss)?])
        }
        Change::Page(ChangePage::Label { page, labels, .. }) => {
            let page = confluence::page(page, base)?;
            printer.steps(&[pages::label(connected()?, &page, labels)?])
        }
        Change::Page(ChangePage::Attach { page, file, new_version, .. }) => {
            let page = confluence::page(page, base)?;
            let files = attachments::read(file)?;
            printer.steps(&[attachments::to_page(connected()?, &page, files, *new_version)?])
        }
        Change::Page(ChangePage::Delete { page, body_hash, .. }) => {
            let page = confluence::page(page, base)?;
            let (found, old) = confluence::old_page(connected()?, &page)?;
            let space = found["space"]["key"].as_str().unwrap_or("-");
            let effect = format!("It goes to the trash of space {space}, and the pages below it stay.");
            printer.delete(&old, body_hash, confluence::url_of(base, &found), &effect, || Ok(Contents::default()))
        }
        Change::Page(ChangePage::DeleteComment { page, comment, body_hash, .. }) => {
            let page = confluence::page(page, base)?;
            let (found, old) = confluence::old_comment(connected()?, &page, comment)?;
            let contents = || confluence::contents(connected()?, &found);
            let effect = format!("{FOR_GOOD} The replies to it stay.");
            printer.delete(&old, body_hash, confluence::url_of(base, &found), &effect, contents)
        }
        Change::Page(ChangePage::DeleteAttachment { page, name, .. }) => {
            let page = confluence::page(page, base)?;
            printer.steps(&[attachments::delete_from_page(connected()?, &page, name)?])
        }
        Change::Page(ChangePage::DeleteUnusedImages { page, .. }) => {
            let page = confluence::page(page, base)?;
            let (found, old) = confluence::old_page(connected()?, &page)?;
            let unused = confluence::contents(connected()?, &found)?.unused();
            let space = found["space"]["key"].as_str().unwrap_or("-");
            let effect = format!(
                "They go to the trash of space {space}. Old versions of the page and other pages lose them too."
            );
            printer.delete_images(&old.name, &effect, &unused)
        }
    }
}

/// What `steps` gives for each of `issues`, which are keys or URLs. It must not change anything: if it refuses one issue,
/// none is changed, and the refusal has the reasons of all.
fn each(issues: &[String], mut steps: impl FnMut(&str) -> Result<Steps, Failure>) -> Result<Vec<Steps>, Failure> {
    let keys = issues.iter().map(|issue| jira::key(issue)).collect::<Result<Vec<_>, _>>()?;
    let (mut all, mut refused) = (Vec::<Steps>::new(), Vec::<(String, Vec<&str>)>::new());
    for key in &keys {
        match steps(key) {
            // The name has the key that the server gives, which can differ from `key` in capitals or after a move.
            Ok(steps) if all.iter().any(|known| known.name == steps.name) => {
                return Err(Failure::refused(format!("{} is given twice; {UNCHANGED}", steps.name)));
            }
            Ok(steps) => all.push(steps),
            Err(failure) if keys.len() == 1 => return Err(failure),
            Err(failure) if failure.code == Failure::REFUSED => {
                match refused.iter_mut().find(|(reason, _)| *reason == failure.message) {
                    Some((_, keys)) => keys.push(key),
                    None => refused.push((failure.message, vec![key])),
                }
            }
            Err(failure) => {
                return Err(Failure { message: format!("{key}: {}", failure.message), ..failure }.and(UNCHANGED));
            }
        }
    }
    if refused.is_empty() {
        return Ok(all);
    }
    let reasons: String = refused.iter().map(|(reason, keys)| format!("\n{}: {reason}", keys.join(", "))).collect();
    Err(Failure::refused(format!("{UNCHANGED}, as not all of the issues can be changed like this:{reasons}")))
}

const FOR_GOOD: &str = "Nothing can bring it back.";

/// Attaches the images and says if there were any.
fn attach_missing(client: &Client<'_>, attachments: &Url, missing: &[&Image]) -> Result<bool, Failure> {
    attach(client, attachments, missing).map(|()| !missing.is_empty())
}

type Convert<'a> = &'a dyn Fn(&str, &dyn Fn(&str) -> Option<Vec<u8>>, Draw<'_>) -> Result<Body, String>;

/// A body in Markdown.
struct Text {
    /// Where it is from.
    name: String,
    markdown: String,
    /// Where the images are that it shows by a relative path.
    folder: PathBuf,
}

/// The body in `file`, or in stdin for `-`. The images are beside `file`, or in the working directory.
fn read(file: &Path) -> Result<Text, Failure> {
    let (name, markdown) = if file == Path::new("-") {
        ("stdin".to_owned(), std::io::read_to_string(std::io::stdin()))
    } else {
        (file.display().to_string(), std::fs::read_to_string(file))
    };
    let markdown = markdown.map_err(|e| Failure::refused(format!("cannot read {name}: {e}")))?;
    Ok(Text { name, markdown, folder: file.parent().unwrap_or(Path::new("")).to_owned() })
}

impl Text {
    /// The body in the format of the server.
    fn convert(
        &self,
        convert: impl FnOnce(&str, &dyn Fn(&str) -> Option<Vec<u8>>, Draw<'_>) -> Result<Body, String>,
    ) -> Result<Body, Failure> {
        let Self { name, markdown, folder } = self;
        let file = |path: &str| std::fs::read(folder.join(path)).ok();
        let body = convert(markdown, &file, &mermaid::draw)
            .map_err(|e| Failure::refused(format!("cannot convert {name}: {e}")))?;
        if body.text.trim().is_empty() {
            return Err(Failure::refused(format!("the body from {name} is empty")));
        }
        Ok(body)
    }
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
    images.iter().map(|image| jira::one_line(&image.borrow().name)).collect::<Vec<_>>().join(", ")
}

fn sized(image: &Image) -> String {
    format!("{} ({} bytes)", jira::one_line(&image.name), image.content.len())
}

pub const WIKI: &str = "Jira wiki markup";
pub const STORAGE: &str = "Confluence storage format";
const CHANGED_STORAGE: &str = "Confluence storage format; what has the same Markdown as before is unchanged";

fn shown(what: &str, format: &str, body: &Body) -> String {
    let note = if body.lost.is_empty() { String::new() } else { format!("; simplified: {}", body.lost) };
    let images: Vec<_> = body.images.iter().map(sized).collect();
    let images = if images.is_empty() { String::new() } else { format!("Attachments: {}\n", images.join(", ")) };
    format!("{images}\n{what} ({format}{note}):\n{}\n", body.text)
}

/// What a change does that its text does not say.
#[derive(Default)]
struct Effects {
    /// As in `Old`.
    removed: Option<String>,
    broken_links: BTreeSet<String>,
    /// The images that nothing shows any more.
    unshown: Vec<String>,
}

impl Effects {
    fn text(&self) -> String {
        let mut text = String::new();
        if let Some(removed) = &self.removed {
            text += &format!("removed with its text: {removed}\n");
        }
        if !self.broken_links.is_empty() {
            let names: Vec<_> = self.broken_links.iter().map(|name| format!("#{}", jira::one_line(name))).collect();
            text += &format!("links to a heading or an anchor that is gone: {}\n", names.join(", "));
        }
        text + &unshown_text(&self.unshown)
    }
}

pub fn unshown_text(names: &[String]) -> String {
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
    /// Makes the changes of one issue after the other, each in their order.
    fn steps(&self, all: &[Steps]) -> Result<Output, Failure> {
        let Selected { name: server, base, .. } = self.server;
        let steps: Vec<_> = all.iter().flat_map(|one| one.steps.iter().map(move |step| (&one.name, step))).collect();
        let line = |(name, (lines, _)): &(&String, &(String, Request))| {
            let line = lines.trim_end().replace('\n', ", ");
            if all.len() == 1 { line } else { format!("{name} ({line})") }
        };
        let mut answers = Vec::new();
        for (index, (_, (_, request))) in steps.iter().enumerate() {
            let Some(client) = self.client else { break };
            let answer = client.send(request).map_err(|mut failure| {
                // The version is not the next one any more.
                if failure.status == Some(409) && !request.body["version"].is_null() {
                    failure.code = if index == 0 { Failure::REFUSED } else { failure.code };
                    failure = failure.and("somebody else was faster; read it again");
                }
                let made: Vec<_> = steps[..index].iter().map(line).collect();
                let left: Vec<_> = steps[index + usize::from(failure.unsure)..].iter().map(line).collect();
                let unsure = format!("this may have been changed all the same: {}", line(&steps[index]));
                [("changed", made), ("not changed", left)]
                    .into_iter()
                    .filter(|(_, lines)| !lines.is_empty())
                    .fold(failure.if_unsure(&unsure), |failure, (what, lines)| {
                        failure.and(&format!("{what}: {}", lines.join(", ")))
                    })
            })?;
            answers.push(answer);
        }
        let lines = |one: &Steps| one.steps.iter().map(|(lines, _)| lines.as_str()).collect::<String>();
        if self.json {
            let mut answers = answers.into_iter();
            let each = all.iter().map(|one| {
                let (name, url, changes) = (&one.name, &one.url, lines(one));
                let changes: Vec<_> = changes.lines().collect();
                if self.client.is_some() {
                    let answers: Vec<_> = answers.by_ref().take(one.steps.len()).collect();
                    json!({"name": name, "url": url, "changed": changes, "responses": answers})
                } else {
                    let requests: Vec<_> = one.steps.iter().map(|(_, request)| request).collect();
                    json!({"name": name, "url": url, "changes": changes, "requests": requests})
                }
            });
            let mut each: Vec<_> = each.collect();
            let mut out = if all.len() == 1 { each.remove(0) } else { json!({"issues": each}) };
            out["server"] = json!(server);
            return Ok(Output { text: crate::json_line(&out), note: None });
        }
        let each = all.iter().map(|one| match self.client {
            _ if one.steps.is_empty() => format!("No change of {}\n{} (server {server})\n", one.name, one.url),
            None => format!("Change of {}\n{}", one.name, lines(one)),
            Some(_) => format!("Changed {}\n{} (server {server})\n{}", one.name, one.url, lines(one)),
        });
        let each = each.collect::<Vec<_>>().join("\n");
        let text = match self.client {
            None if !steps.is_empty() => format!("{}\n\n{each}", preview("changed", server, base)),
            _ => each,
        };
        Ok(Output { text, note: None })
    }

    /// Makes the new page, and then gives it the labels.
    fn copy(&self, copy: &Copy) -> Result<Output, Failure> {
        let Selected { name: server, base, .. } = self.server;
        let Copy { post, files, labels, place, source_space, links, left } = copy;
        let shown_labels = labels.join(", ");
        let send = |client: &Client<'_>| {
            let made = if files.is_empty() { create(client, post) } else { create_page(client, post, files) }.map_err(
                |failure| {
                    let note = format!("labels not added: {shown_labels}");
                    if labels.is_empty() { failure } else { failure.and(&note) }
                },
            )?;
            if !labels.is_empty() {
                let id = confluence::text(&made["id"]);
                client.send(&pages::add_labels(base, &id, labels)).map_err(|failure| {
                    let done =
                        if failure.unsure { "it may have got its labels all the same" } else { "labels not added" };
                    failure.and(&format!(
                        "page {id} was created, so do not create it again; {done}: {shown_labels}; page label adds them"
                    ))
                })?;
            }
            Ok(made)
        };
        let answer = self.client.map(send).transpose()?;
        if self.json {
            let files = files.iter().map(|file| json!({"name": file.name, "bytes": file.content.len()}));
            let mut out = json!({
                "server": server, "attachments": files.collect::<Vec<_>>(), "labels": labels, "changed_links": links,
                "not_copied": left
            });
            match answer {
                Some(answer) => out["response"] = answer,
                None => out["request"] = json!(post),
            }
            return Ok(Output { text: crate::json_line(&out), note: None });
        }
        let changed = |word: &str| format!("{word} that named no space and now name {source_space}");
        let (count, but) = if *links == 0 { (String::new(), "") } else { (links.to_string(), " but for these links") };
        let line =
            |name: &str, value: &str| if value.is_empty() { String::new() } else { format!("{name}: {value}\n") };
        let text = match answer {
            None => {
                let sizes: Vec<_> = files.iter().map(sized).collect();
                let or_dash = |list: String| if list.is_empty() { "-".to_owned() } else { list };
                let (files, labels) = (or_dash(sizes.join(", ")), or_dash(shown_labels));
                let size = post.body["body"]["storage"]["value"].as_str().map_or(0, str::len);
                format!(
                    "{}\n\nNew page\n{place}Attachments: {files}\nLabels: {labels}\n{}Not copied: {left}\n\
                     Body: as it is{but}, {size} bytes of {STORAGE}\n",
                    preview("sent", server, base),
                    line(&changed("Links"), &count)
                )
            }
            Some(made) => format!(
                "Created {} (server {server})\n{}{}{}not copied: {left}\n",
                confluence::made_text("page", &made),
                line("attached", &names(files)),
                line("labels", &shown_labels),
                line(&changed("links"), &count)
            ),
        };
        Ok(Output { text, note: None })
    }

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
        let effects = &Effects { unshown: unshown(body, "", contents)?, ..Effects::default() };
        let request = Request::delete(url);
        let effect = format!("{effect}\n{}", effects.text());
        let about = format!("Deletion of {name}\n{effect}\nBody ({format}):\n{body}\n");
        let send = |client: &Client<'_>| {
            client.send(&request).map_err(|failure| {
                let done = if failure.unsure { "may have been deleted all the same" } else { "was not deleted" };
                failure.and(&format!("{name} {done}"))
            })
        };
        self.finish(&request, &Body::default(), effects, &about, send, |_| name.clone())
    }

    /// Deletes `unused`, which are images of `name`, one by one.
    fn delete_images(&self, name: &str, effect: &str, unused: &[Attachment]) -> Result<Output, Failure> {
        let Selected { name: server, base, .. } = self.server;
        let names: Vec<_> = unused.iter().map(|image| image.name.as_str()).collect();
        let requests: Vec<_> = unused.iter().map(|image| Request::delete(image.url.clone())).collect();
        for (index, request) in requests.iter().enumerate() {
            let Some(client) = self.client else { break };
            client.send(request).map_err(|failure| {
                let left = &names[index + usize::from(failure.unsure)..];
                let mut failure = failure.if_unsure(&format!("{} may have been deleted all the same", names[index]));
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
            (None, true) => crate::json_line(&json!({"server": server, "requests": requests, "images": names})),
            (Some(_), true) => crate::json_line(&json!({"server": server, "deleted": names})),
            _ if names.is_empty() => format!("No unused images of {name} (server {server})\n"),
            (None, false) => {
                format!("{}\n\nDeletion of {count}\n{effect}\n\n{list}", preview("changed", server, base))
            }
            (Some(_), false) => format!("Deleted {count} (server {server})\n{list}"),
        };
        Ok(Output { text, note: None })
    }

    /// Puts `body` in place of `old`, which is what the caller has read. `contents` gives what else is there, and `prepare`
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
        let loss = match &old.loss {
            None => String::new(),
            Some(loss) if replace.allow_loss => format!("Removes what Markdown cannot hold: {loss}\n"),
            Some(loss) => {
                return Err(Failure::refused(format!(
                    "the change of {name} loses what Markdown cannot hold: {loss}; {UNCHANGED}; --allow-loss makes it \
                     all the same"
                )));
            }
        };
        let effects = &Effects {
            removed: old.removed.clone(),
            broken_links: old.broken_links.clone(),
            unshown: unshown(&old.body, &body.text, contents)?,
        };
        let (effects_text, new) = (effects.text(), shown("New body", old.format, body));
        let note = request.body["version"]["message"].as_str();
        let note = note.map_or(String::new(), |note| format!("Note: {}\n", jira::one_line(note)));
        let about = format!("Change of {name}\n{note}{loss}{effects_text}{new}");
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
        self.finish(request, body, effects, &about, send, |_| format!("{name}\n{}", old.url))
    }

    /// `about` is the text of a preview, `send` sends `post` with the images of `body`, and `made` gives the text for its
    /// answer.
    fn finish(
        &self,
        post: &Request,
        body: &Body,
        effects: &Effects,
        about: &str,
        send: impl FnOnce(&Client<'_>) -> Result<Value, Failure>,
        made: impl Fn(&Value) -> String,
    ) -> Result<Output, Failure> {
        let Selected { name, base, .. } = self.server;
        let Body { lost, images, .. } = body;
        let simplified = (!lost.is_empty()).then(|| lost.to_string());
        let answer = self.client.map(send).transpose()?;
        let is_new = matches!(post.method, Method::Post);
        let line = |mut out: Value| {
            if !is_new {
                out["unshown"] = json!(effects.unshown);
            }
            if matches!(post.method, Method::Put) {
                out["removed"] = json!(effects.removed);
                out["broken_links"] = json!(effects.broken_links);
            }
            crate::json_line(&out)
        };
        let text = match (answer, self.json) {
            (None, true) => {
                let images = images.iter().map(|image| match &*image.media_type {
                    "image/svg+xml" => json!({"name": image.name, "content": String::from_utf8_lossy(&image.content)}),
                    _ => json!({"name": image.name, "bytes": image.content.len()}),
                });
                let attachments: Vec<Value> = images.collect();
                line(json!({"server": name, "request": post, "attachments": attachments, "simplified": simplified}))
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
                format!("{done} {} (server {name})\n{attached}{simplified}{}", made(&answer), effects.text())
            }
        };
        Ok(Output { text, note: None })
    }
}
