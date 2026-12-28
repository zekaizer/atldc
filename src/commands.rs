//! The commands that `preview` shows and `write` sends. Both get their request here, so the two cannot differ.

mod print;
mod send;

use std::cell::{LazyCell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dc_markup::{
    Body, Changed, Draw, Lost, Macros, Stored, USER_KEY, change_storage, markdown_to_storage, markdown_to_wiki,
};
use serde_json::{Map, Value, json};

use crate::change::{Contents, Old, STORAGE, Steps, UNCHANGED, WIKI};
use crate::cli::{Change, ChangeIssue, ChangePage, Replace};
use crate::fields::Boards;
use crate::http::{Client, Failure, Request};
use crate::parts::Output;
use crate::servers::{Access, Call, Selected};
use crate::{attachments, confluence, copy, fields, jira, links, mermaid, pages, theme, worklog};
use print::{Effects, Printer, shown};
use send::{attach_missing, create, create_comment, create_page, create_then_attach};

/// Sends the change if the call is more than a `Read`. Else shows what would be sent, and connects only to look at what
/// exists.
pub fn run<'a>(
    change: &Change,
    call: &Call<'_>,
    server: &Selected<'a>,
    connect: impl FnOnce() -> Result<Client<'a>, String>,
) -> Result<Output, Failure> {
    let connection = LazyCell::new(connect);
    let connected = || connection.as_ref().map_err(|e| Failure::refused(e.clone()));
    let client = match call.access {
        Access::Read => None,
        Access::Write | Access::Delete => Some(connected()?),
    };
    let printer = Printer { server, client, json: call.json };
    match change {
        Change::Issue(change) => change_issue(change, &printer, connected),
        Change::Page(change) => change_page(change, &printer, connected),
    }
}

fn change_issue<'a>(
    change: &ChangeIssue,
    printer: &Printer<'_>,
    connected: impl Fn() -> Result<&'a Client<'a>, Failure>,
) -> Result<Output, Failure> {
    let base = printer.server.base;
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
    match change {
        ChangeIssue::Create { project, kind, title, parent, body_file, set, fields_file, .. } => {
            let parent = parent.as_deref().map(jira::key).transpose()?;
            let body = body_file.as_ref().map(|file| read(file)?.to_wiki()).transpose()?;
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
        ChangeIssue::Comment { issue, body, .. } => {
            let key = jira::key(issue)?;
            let body = read(&body.body_file)?.to_wiki()?;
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
        ChangeIssue::LogWork { issue, time, started, body_file, .. } => {
            let key = jira::key(issue)?;
            let body = body_file.as_ref().map(|file| read(file)?.to_wiki()).transpose()?;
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
        ChangeIssue::Update { issue, replace, .. } => {
            let key = jira::key(issue)?;
            let body = read(&replace.body.body_file)?.to_wiki()?;
            let old = jira::old_issue(connected()?, &key)?;
            replace_text(&key, &old, replace, &jira::update(base, &key, &body.text), &body)
        }
        ChangeIssue::UpdateComment { issue, comment, replace, .. } => {
            let key = jira::key(issue)?;
            let body = read(&replace.body.body_file)?.to_wiki()?;
            let old = jira::old_comment(connected()?, &key, comment)?;
            replace_text(&key, &old, replace, &jira::update_comment(base, &key, comment, &body.text), &body)
        }
        ChangeIssue::Transition { issue, to, set, .. } => {
            let (client, boards) = (connected()?, Boards::default());
            printer.steps(&each(issue, |key| fields::transition(client, &boards, key, to, set))?)
        }
        ChangeIssue::Edit { issue, entries, .. } => {
            let (client, boards) = (connected()?, Boards::default());
            printer.steps(&each(issue, |key| fields::edit(client, &boards, key, entries))?)
        }
        ChangeIssue::Attach { issue, file, .. } => {
            let key = jira::key(issue)?;
            let files = attachments::read(file)?;
            printer.steps(&[attachments::to_issue(connected()?, &key, files)?])
        }
        ChangeIssue::Rank { issue, place, .. } => {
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
        ChangeIssue::Link { issue, relation, other, .. } => {
            let (key, other) = (jira::key(issue)?, jira::key(other)?);
            printer.steps(&[links::link(connected()?, &key, relation, &other)?])
        }
        ChangeIssue::Unlink { issue, relation, other, .. } => {
            let (key, other) = (jira::key(issue)?, jira::key(other)?);
            printer.steps(&[links::unlink(connected()?, &key, relation, &other)?])
        }
        ChangeIssue::LinkUrl { issue, url, title, .. } => {
            printer.steps(&[links::link_url(connected()?, &jira::key(issue)?, url, title.as_deref())?])
        }
        ChangeIssue::UnlinkUrl { issue, url, .. } => {
            printer.steps(&[links::unlink_url(connected()?, &jira::key(issue)?, url)?])
        }
        ChangeIssue::Delete { issue, body_hash, .. } => {
            let key = jira::key(issue)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let effect = format!("{FOR_GOOD} {}", jira::goes_with(&found));
            printer.delete(&old, body_hash, jira::issue_url(base, &key), &effect, || Ok(Contents::default()))
        }
        ChangeIssue::DeleteComment { issue, comment, body_hash, .. } => {
            let key = jira::key(issue)?;
            let (found, old) = jira::old_comment(connected()?, &key, comment)?;
            let contents = || jira::contents(connected()?, &found);
            printer.delete(&old, body_hash, jira::comment_url(base, &key, comment), FOR_GOOD, contents)
        }
        ChangeIssue::DeleteAttachment { issue, name, .. } => {
            let key = jira::key(issue)?;
            printer.steps(&[attachments::delete_from_issue(connected()?, &key, name)?])
        }
        ChangeIssue::DeleteUnusedImages { issue, .. } => {
            let key = jira::key(issue)?;
            let (found, old) = jira::old_issue(connected()?, &key)?;
            let unused = jira::contents(connected()?, &found)?.unused();
            printer.delete_images(&old.name, "Nothing can bring them back.", &unused)
        }
    }
}

fn change_page<'a>(
    change: &ChangePage,
    printer: &Printer<'_>,
    connected: impl Fn() -> Result<&'a Client<'a>, Failure>,
) -> Result<Output, Failure> {
    let server = printer.server;
    let base = server.base;
    match change {
        ChangePage::Create { space, title, parent, body, .. } => {
            let parent = parent.as_ref().map(|parent| confluence::page(parent, base)).transpose()?;
            let body = read(&body.body_file)?.to_storage(server.confluence_macros)?;
            let parent = parent.map(|parent| confluence::parent_id(printer.client, &parent, space)).transpose()?;
            let post = confluence::create(base, space, title, parent.as_deref(), &body.text);
            let parent = parent.map_or(String::new(), |parent| format!("Parent: {parent}\n"));
            let about = format!("New page\nSpace: {space}\nTitle: {title}\n{parent}{}", shown("Body", STORAGE, &body));
            let send = |client: &Client<'_>| {
                confluence::refuse_unknown(client, server, &body)?;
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
        ChangePage::Copy { page, title, space, parent, allow_loss, .. } => {
            let page = confluence::page(page, base)?;
            let parent = parent.as_ref().map(|parent| confluence::page(parent, base)).transpose()?;
            printer.copy(&copy::of(connected()?, &page, title, space.as_deref(), parent.as_ref(), *allow_loss)?)
        }
        ChangePage::Comment { page, reply_to, body, .. } => {
            let page = confluence::page(page, base)?;
            let body = read(&body.body_file)?.to_storage(server.confluence_macros)?;
            let find = |id: &String| confluence::show_comment(connected()?, &page, id);
            let answered = reply_to.as_ref().map(find).transpose()?;
            let page = match &answered {
                Some(comment) => confluence::page_of(comment).to_owned(),
                None => confluence::page_id(printer.client, &page)?,
            };
            let post = confluence::comment(base, &page, answered.as_ref(), &body.text);
            let reply = answered.map_or(String::new(), |comment| {
                format!("Reply to: {}, {}\n", confluence::text(&comment["id"]), confluence::origin(&comment))
            });
            let about = format!("New comment\nPage: {page}\n{reply}{}", shown("Body", STORAGE, &body));
            let send = |client: &Client<'_>| {
                confluence::refuse_unknown(client, server, &body)?;
                let missing = confluence::missing(client, &page, &body.images)?;
                create_comment(client, &post, &confluence::attachments_url(base, &page), &missing)
            };
            let made = |made: &Value| confluence::made_text("comment", made);
            printer.finish(&post, &body, &Effects::default(), &about, send, made)
        }
        ChangePage::Update { page, replace, note, .. } => {
            let page = confluence::page(page, base)?;
            let text = read(&replace.body.body_file)?;
            let client = connected()?;
            replace_content(printer, client, confluence::old_page(client, &page)?, replace, &text, note.as_deref())
        }
        ChangePage::UpdateComment { page, comment, replace, .. } => {
            let page = confluence::page(page, base)?;
            let text = read(&replace.body.body_file)?;
            let client = connected()?;
            replace_content(printer, client, confluence::old_comment(client, &page, comment)?, replace, &text, None)
        }
        ChangePage::Restore { page, version, body_hash, note, .. } => {
            let page = confluence::page(page, base)?;
            printer.steps(&[pages::restore(connected()?, &page, *version, body_hash, note.as_deref())?])
        }
        ChangePage::Rename { page, title, .. } => {
            let page = confluence::page(page, base)?;
            printer.steps(&[pages::rename(connected()?, &page, title)?])
        }
        ChangePage::Move { page, parent, allow_loss, .. } => {
            let (page, parent) = (confluence::page(page, base)?, confluence::page(parent, base)?);
            printer.steps(&[pages::move_below(connected()?, &page, &parent, *allow_loss)?])
        }
        ChangePage::Label { page, labels, .. } => {
            let page = confluence::page(page, base)?;
            printer.steps(&[pages::label(connected()?, &page, labels)?])
        }
        ChangePage::Attach { page, file, new_version, .. } => {
            let page = confluence::page(page, base)?;
            let files = attachments::read(file)?;
            printer.steps(&[attachments::to_page(connected()?, &page, files, *new_version)?])
        }
        ChangePage::Delete { page, body_hash, .. } => {
            let page = confluence::page(page, base)?;
            let (found, old) = confluence::old_page(connected()?, &page)?;
            let space = found["space"]["key"].as_str().unwrap_or("-");
            let effect = format!("It goes to the trash of space {space}, and the pages below it stay.");
            printer.delete(&old, body_hash, confluence::url_of(base, &found), &effect, || Ok(Contents::default()))
        }
        ChangePage::DeleteComment { page, comment, body_hash, .. } => {
            let page = confluence::page(page, base)?;
            let (found, old) = confluence::old_comment(connected()?, &page, comment)?;
            let contents = || confluence::contents(connected()?, &found);
            let effect = format!("{FOR_GOOD} The replies to it stay.");
            printer.delete(&old, body_hash, confluence::url_of(base, &found), &effect, contents)
        }
        ChangePage::DeleteAttachment { page, name, .. } => {
            let page = confluence::page(page, base)?;
            printer.steps(&[attachments::delete_from_page(connected()?, &page, name)?])
        }
        ChangePage::DeleteUnusedImages { page, .. } => {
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

/// Replaces a page or a comment on it. Its images are asked for only if the body is the one that was read.
fn replace_content(
    printer: &Printer<'_>,
    client: &Client<'_>,
    (found, old): (Value, Old),
    replace: &Replace,
    text: &Text,
    note: Option<&str>,
) -> Result<Output, Failure> {
    old.check(&replace.body_hash)?;
    let Selected { base, confluence_macros: macros, .. } = printer.server;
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
    let space = confluence::space_of(&found);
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
    let contents = || confluence::contents(client, &found);
    let put = confluence::update(base, &found, &body.text, note);
    printer.replace(old, replace, &put, body, contents, |client| {
        confluence::refuse_unknown(client, printer.server, body)?;
        let missing = confluence::missing(client, page, &body.images)?;
        attach_missing(client, &confluence::attachments_url(base, page), &missing)
    })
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
    fn to_wiki(&self) -> Result<Body, Failure> {
        self.convert(|markdown, file, draw| markdown_to_wiki(markdown, file, draw, &theme::MARKUP))
    }

    fn to_storage(&self, macros: &Macros) -> Result<Body, Failure> {
        self.convert(|markdown, file, draw| markdown_to_storage(markdown, file, draw, macros, &theme::MARKUP))
    }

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

const CHANGED_STORAGE: &str = "Confluence storage format; what has the same Markdown as before is unchanged";
