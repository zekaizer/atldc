//! What `preview` and `write` print for a change. `write` sends it first.

use std::borrow::Borrow;
use std::collections::BTreeSet;

use dc_markup::{Body, Changed, Image};
use serde_json::{Value, json};
use url::Url;

use super::send::{create, create_page, names};
use crate::change::{Attachment, Contents, Old, STORAGE, Steps, UNCHANGED, unshown, unshown_text};
use crate::cli::Replace;
use crate::copy::Copy;
use crate::http::{Client, Failure, Method, Request};
use crate::parts::Output;
use crate::servers::Selected;
use crate::{confluence, jira, pages};

fn sized(image: &Image) -> String {
    format!("{} ({} bytes)", jira::one_line(&image.name), image.content.len())
}

pub fn shown(what: &str, format: &str, body: &Body) -> String {
    let note = if body.lost.is_empty() { String::new() } else { format!("; simplified: {}", body.lost) };
    let images: Vec<_> = body.images.iter().map(sized).collect();
    let images = if images.is_empty() { String::new() } else { format!("Attachments: {}\n", images.join(", ")) };
    format!("{images}\n{what} ({format}{note}):\n{}\n", body.text)
}

/// What a change does that its text does not say.
#[derive(Default)]
pub struct Effects {
    /// As in `dc_markup::Changed`.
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

/// The first line of a preview.
fn preview(not_done: &str, server: &str, base: &Url) -> String {
    format!("Preview: nothing was {not_done}. The same command with write sends this to server {server} at {base}")
}

/// `failure` with what the requests before the one at `index` have `done`, and what is left. The one at `index` is in
/// neither if it is not sure. `names` has a name for each request.
fn stopped(failure: Failure, index: usize, done: &str, names: &[impl Borrow<str>]) -> Failure {
    let left = &names[index + usize::from(failure.unsure)..];
    let lists = [(done.to_owned(), &names[..index]), (format!("not {done}"), left)];
    let lists = lists.into_iter().filter(|(_, names)| !names.is_empty());
    lists.fold(failure, |failure, (what, names)| failure.and(&format!("{what}: {}", names.join(", "))))
}

pub struct Printer<'a> {
    pub server: &'a Selected<'a>,
    /// None for a preview.
    pub client: Option<&'a Client<'a>>,
    pub json: bool,
}

impl Printer<'_> {
    /// Makes the changes of one issue after the other, each in their order.
    pub fn steps(&self, all: &[Steps]) -> Result<Output, Failure> {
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
                let lines: Vec<_> = steps.iter().map(line).collect();
                let unsure = format!("this may have been changed all the same: {}", lines[index]);
                stopped(failure.if_unsure(&unsure), index, "changed", &lines)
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
    pub fn copy(&self, copy: &Copy) -> Result<Output, Failure> {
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
    pub fn delete(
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
    pub fn delete_images(&self, name: &str, effect: &str, unused: &[Attachment]) -> Result<Output, Failure> {
        let Selected { name: server, base, .. } = self.server;
        let names: Vec<_> = unused.iter().map(|image| image.name.as_str()).collect();
        let requests: Vec<_> = unused.iter().map(|image| Request::delete(image.url.clone())).collect();
        for (index, request) in requests.iter().enumerate() {
            let Some(client) = self.client else { break };
            client.send(request).map_err(|failure| {
                let unsure = format!("{} may have been deleted all the same", names[index]);
                stopped(failure.if_unsure(&unsure), index, "deleted", &names)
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

    /// Puts the body of `changed` in place of `old`, which is what the caller has read. `contents` gives what else is
    /// there, and `prepare` does what comes before `request` and says if it attached images.
    pub fn replace(
        &self,
        old: &Old,
        replace: &Replace,
        request: &Request,
        changed: &Changed,
        contents: impl Fn() -> Result<Contents, Failure>,
        prepare: impl Fn(&Client<'_>) -> Result<bool, Failure>,
    ) -> Result<Output, Failure> {
        let (name, Changed { body, lost, removed, broken_links }) = (&old.name, changed);
        let loss = match lost {
            lost if lost.is_empty() => String::new(),
            lost if replace.allow_loss => format!("Removes what Markdown cannot hold: {lost}\n"),
            lost => {
                return Err(Failure::refused(format!(
                    "the change of {name} loses what Markdown cannot hold: {lost}; {UNCHANGED}; --allow-loss makes it \
                     all the same"
                )));
            }
        };
        let effects = &Effects {
            removed: (!removed.is_empty()).then(|| removed.to_string()),
            broken_links: broken_links.clone(),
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
    pub fn finish(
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
