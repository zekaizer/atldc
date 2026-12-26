//! The commands that `preview` shows and `write` sends. Both get their request here, so the two cannot differ.

use std::path::Path;

use dc_markup::{Converted, Lost, markdown_to_storage};
use serde_json::{Value, json};

use crate::cli::{Change, ChangePage};
use crate::confluence;
use crate::http::{Client, Failure, Post};
use crate::parts::Output;
use crate::servers::Selected;

/// Sends the change. Without a client, shows what would be sent.
pub fn run(change: &Change, server: &Selected<'_>, client: Option<&Client<'_>>, json: bool) -> Result<Output, Failure> {
    let base = server.base;
    let printer = Printer { server, client, json };
    match change {
        Change::Page(ChangePage::Create { space, title, parent, body, .. }) => {
            let parent = parent.as_ref().map(|parent| confluence::page(parent, base)).transpose();
            let parent = parent.map_err(Failure::refused)?;
            let body = read(&body.body_file, markdown_to_storage)?;
            let parent = parent.map(|parent| confluence::parent_id(client, &parent, space)).transpose()?;
            let post = confluence::create(base, space, title, parent.as_deref(), &body.text);
            let parent = parent.map_or(String::new(), |parent| format!("Parent: {parent}\n"));
            let about = format!("New page\nSpace: {space}\nTitle: {title}\n{parent}{}", shown("Body", STORAGE, &body));
            printer.finish(&post, &body.lost, &about, |made| confluence::made_text("page", made))
        }
        Change::Page(ChangePage::Comment { page, body, .. }) => {
            let page = confluence::page(page, base).map_err(Failure::refused)?;
            let body = read(&body.body_file, markdown_to_storage)?;
            let page = confluence::page_id(client, &page)?;
            let post = confluence::comment(base, &page, &body.text);
            let about = format!("New comment\nPage: {page}\n{}", shown("Body", STORAGE, &body));
            printer.finish(&post, &body.lost, &about, |made| confluence::made_text("comment", made))
        }
        Change::Issue(_) => {
            let message = format!("this command is not implemented yet (server {}, {base})", server.name);
            Err(Failure::new(Failure::OTHER, message))
        }
    }
}

/// The body in `file`, or in stdin for `-`, in the format of the server.
fn read(file: &Path, convert: fn(&str) -> Result<Converted, String>) -> Result<Converted, Failure> {
    let (name, markdown) = if file == Path::new("-") {
        ("stdin".to_owned(), std::io::read_to_string(std::io::stdin()))
    } else {
        (file.display().to_string(), std::fs::read_to_string(file))
    };
    let markdown = markdown.map_err(|e| Failure::refused(format!("cannot read {name}: {e}")))?;
    let body = convert(&markdown).map_err(|e| Failure::refused(format!("cannot convert {name}: {e}")))?;
    if body.text.trim().is_empty() {
        return Err(Failure::refused(format!("the body from {name} is empty")));
    }
    Ok(body)
}

const STORAGE: &str = "Confluence storage format";

fn shown(what: &str, format: &str, body: &Converted) -> String {
    let note = if body.lost.is_empty() { String::new() } else { format!("; simplified: {}", body.lost) };
    format!("\n{what} ({format}{note}):\n{}\n", body.text)
}

struct Printer<'a> {
    server: &'a Selected<'a>,
    client: Option<&'a Client<'a>>,
    json: bool,
}

impl Printer<'_> {
    /// `about` is the text of a preview, `made` gives the text for the answer to the POST.
    fn finish(
        &self,
        post: &Post,
        lost: &Lost,
        about: &str,
        made: impl Fn(&Value) -> String,
    ) -> Result<Output, Failure> {
        let Selected { name, base, .. } = self.server;
        let simplified = (!lost.is_empty()).then(|| lost.to_string());
        let answer = self.client.map(|client| client.post(post)).transpose()?;
        let text = match (answer, self.json) {
            (None, true) => {
                let request = json!({"method": "POST", "url": post.url, "body": post.body});
                format!("{}\n", json!({"server": name, "request": request, "simplified": simplified}))
            }
            (None, false) => {
                let first = "Preview: nothing was sent. The same command with write sends this to server";
                format!("{first} {name} at {base}\n\n{about}")
            }
            (Some(answer), true) => {
                format!("{}\n", json!({"server": name, "response": answer, "simplified": simplified}))
            }
            (Some(answer), false) => {
                let simplified = simplified.map_or(String::new(), |lost| format!("simplified: {lost}\n"));
                format!("Created {} (server {name})\n{simplified}", made(&answer))
            }
        };
        Ok(Output { text, note: None })
    }
}
